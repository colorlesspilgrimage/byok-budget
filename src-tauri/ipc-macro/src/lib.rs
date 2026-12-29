//! `#[ipc_command]` attribute macro for the thin Tauri command seam.
//!
//! Applied to a local `pub async fn foo_inner(...) -> Result<T, CommandError>` it keeps the
//! original `_inner` function untouched (unit/integration tests keep calling it directly) and
//! emits a matching `#[tauri::command] pub async fn foo(...)` wrapper that forwards to it.
//!
//! Supported parameter shapes (all that the local `commands/*.rs` inner functions use):
//! - `state: &AppState` -> `state: tauri::State<'_, AppState>`, forwarded as `&state` (moved last)
//! - `x: &str` -> `x: String`, forwarded as `x.as_str()`
//! - `x: Option<&str>` -> `x: Option<String>`, forwarded as `x.as_deref()`
//! - `x: &[String]` -> `x: Vec<String>`, forwarded as `&x`
//! - `x: &T` (any other borrowed type) -> `x: T`, forwarded as `&x`
//! - `x: T` (owned value) -> `x: T`, forwarded as `x`
//!
//! Any other shape is rejected at compile time so callers keep a hand-written wrapper instead.

use proc_macro::TokenStream;
use proc_macro2::TokenStream as TokenStream2;
use quote::quote;
use syn::{parse_macro_input, FnArg, GenericArgument, Ident, ItemFn, Pat, PathArguments, Type};

#[proc_macro_attribute]
pub fn ipc_command(_attr: TokenStream, item: TokenStream) -> TokenStream {
    let func = parse_macro_input!(item as ItemFn);
    match expand(func) {
        Ok(tokens) => tokens.into(),
        Err(err) => err.to_compile_error().into(),
    }
}

fn expand(func: ItemFn) -> syn::Result<TokenStream2> {
    if func.sig.asyncness.is_none() {
        return Err(syn::Error::new_spanned(
            &func.sig,
            "#[ipc_command] requires an `async fn` (sync commands keep a hand-written wrapper)",
        ));
    }

    let inner_ident = func.sig.ident.clone();
    let inner_name = inner_ident.to_string();
    let base = inner_name.strip_suffix("_inner").ok_or_else(|| {
        syn::Error::new_spanned(
            &inner_ident,
            "#[ipc_command] must be applied to a function whose name ends in `_inner`",
        )
    })?;
    if base.is_empty() {
        return Err(syn::Error::new_spanned(
            &inner_ident,
            "#[ipc_command] requires a non-empty command name before `_inner`",
        ));
    }
    let wrapper_ident = Ident::new(base, inner_ident.span());
    let output = &func.sig.output;

    let mut wrapper_params: Vec<TokenStream2> = Vec::new();
    let mut call_args: Vec<TokenStream2> = Vec::new();
    let mut state_ident: Option<Ident> = None;

    for arg in &func.sig.inputs {
        let FnArg::Typed(pat_type) = arg else {
            return Err(syn::Error::new_spanned(
                arg,
                "#[ipc_command] does not support `self` receivers",
            ));
        };
        let Pat::Ident(pat_ident) = pat_type.pat.as_ref() else {
            return Err(syn::Error::new_spanned(
                &pat_type.pat,
                "#[ipc_command] requires simple identifier parameters",
            ));
        };
        if pat_ident.by_ref.is_some() || pat_ident.subpat.is_some() {
            return Err(syn::Error::new_spanned(
                &pat_type.pat,
                "#[ipc_command] does not support `ref` bindings or sub-patterns",
            ));
        }
        let ident = pat_ident.ident.clone();
        let ty = pat_type.ty.as_ref();

        if is_app_state_ref(ty) {
            if state_ident.replace(ident.clone()).is_some() {
                return Err(syn::Error::new_spanned(
                    ty,
                    "#[ipc_command] only supports one `&AppState` parameter",
                ));
            }
            // Forward in the inner function's original argument order.
            call_args.push(quote!(&#ident));
            continue;
        }

        let (wrapper_ty, call_arg) = map_param(&ident, ty)?;
        wrapper_params.push(quote!(#ident: #wrapper_ty));
        call_args.push(call_arg);
    }

    // Existing wrappers take every non-state argument first and `state` last (Tauri resolves
    // parameters by name, so the wrapper signature order is free to differ from the inner fn).
    if let Some(state) = &state_ident {
        wrapper_params.push(quote!(#state: tauri::State<'_, AppState>));
    }

    let wrapper = quote! {
        #[tauri::command]
        pub async fn #wrapper_ident(#(#wrapper_params),*) #output {
            #inner_ident(#(#call_args),*).await
        }
    };

    // `func` is emitted verbatim: the original `_inner` function stays unchanged and callable.
    Ok(quote! {
        #func
        #wrapper
    })
}

fn is_app_state_ref(ty: &Type) -> bool {
    let Type::Reference(reference) = ty else {
        return false;
    };
    if reference.mutability.is_some() {
        return false;
    }
    path_is(reference.elem.as_ref(), "AppState")
}

fn path_is(ty: &Type, name: &str) -> bool {
    let Type::Path(type_path) = ty else {
        return false;
    };
    type_path
        .path
        .segments
        .last()
        .is_some_and(|segment| segment.ident == name)
}

fn option_inner(ty: &Type) -> Option<&Type> {
    let Type::Path(type_path) = ty else {
        return None;
    };
    if type_path.qself.is_some() {
        return None;
    }
    let segment = type_path.path.segments.last()?;
    if segment.ident != "Option" {
        return None;
    }
    let PathArguments::AngleBracketed(args) = &segment.arguments else {
        return None;
    };
    if args.args.len() != 1 {
        return None;
    }
    match args.args.first()? {
        GenericArgument::Type(inner) => Some(inner),
        _ => None,
    }
}

fn is_str_ref(ty: &Type) -> bool {
    match ty {
        Type::Reference(reference) => {
            reference.mutability.is_none() && path_is(reference.elem.as_ref(), "str")
        }
        _ => false,
    }
}

fn map_param(ident: &Ident, ty: &Type) -> syn::Result<(TokenStream2, TokenStream2)> {
    // `Option<&str>` -> `Option<String>`, forwarded with `.as_deref()`.
    if let Some(inner) = option_inner(ty) {
        if is_str_ref(inner) {
            return Ok((quote!(Option<String>), quote!(#ident.as_deref())));
        }
        return Ok((quote!(#ty), quote!(#ident)));
    }

    if let Type::Reference(reference) = ty {
        if reference.mutability.is_some() {
            return Err(syn::Error::new_spanned(
                ty,
                "#[ipc_command] does not support mutable references; keep a hand-written wrapper",
            ));
        }
        let elem = reference.elem.as_ref();
        if path_is(elem, "str") {
            return Ok((quote!(String), quote!(#ident.as_str())));
        }
        if let Type::Slice(slice) = elem {
            if path_is(slice.elem.as_ref(), "String") {
                return Ok((quote!(Vec<String>), quote!(&#ident)));
            }
            return Err(syn::Error::new_spanned(
                ty,
                "#[ipc_command] only supports `&[String]` slices; keep a hand-written wrapper",
            ));
        }
        if matches!(elem, Type::Reference(_)) {
            return Err(syn::Error::new_spanned(
                ty,
                "#[ipc_command] does not support nested references; keep a hand-written wrapper",
            ));
        }
        // Borrowed input struct/type -> owned wrapper parameter, forwarded by reference.
        return Ok((quote!(#elem), quote!(&#ident)));
    }

    // Owned value parameter -> passed through unchanged.
    match ty {
        Type::Path(_) | Type::Tuple(_) | Type::Array(_) => Ok((quote!(#ty), quote!(#ident))),
        _ => Err(syn::Error::new_spanned(
            ty,
            "#[ipc_command] does not support this parameter type; keep a hand-written wrapper",
        )),
    }
}
