//! Tauri desktop webview login window for subscription OAuth.

use crate::ai::oauth_browser::BrowserOauthPlan;
use crate::ai::AiError;

static OAUTH_LOGIN_WINDOW_MUTEX: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// Open an isolated in-app browser window for subscription OAuth and intercept the loopback redirect
/// via `on_navigation` before any HTTP request is made to the redirect URI.
pub async fn run_oauth_login_webview(
    app: &tauri::AppHandle,
    plan: BrowserOauthPlan,
) -> Result<String, AiError> {
    use tauri::Manager;
    let _guard = OAUTH_LOGIN_WINDOW_MUTEX.lock().await;

    let label = "subscription-oauth-login";
    if let Some(existing) = app.get_webview_window(label) {
        let _ = existing.close();
    }

    let authorize_url = tauri::Url::parse(&plan.authorize_url)
        .map_err(|e| AiError::Config(format!("invalid authorize URL: {e}")))?;
    let (tx, mut rx) = tokio::sync::oneshot::channel::<Result<String, AiError>>();
    let tx = std::sync::Arc::new(std::sync::Mutex::new(Some(tx)));

    let expected_redirect = plan.redirect_uri.clone();
    let expected_state = plan.state.clone();
    let app_for_nav = app.clone();

    let title = match plan.source {
        "codex_cli" => "Sign in to ChatGPT — byok-budget",
        _ => "Sign in to Claude — byok-budget",
    };

    let window =
        tauri::WebviewWindowBuilder::new(app, label, tauri::WebviewUrl::External(authorize_url))
            .title(title)
            .inner_size(520.0, 780.0)
            .center()
            .on_navigation(move |url| {
                if let Some(res) = crate::ai::oauth_browser::extract_loopback_callback(
                    url,
                    &expected_redirect,
                    &expected_state,
                ) {
                    if let Ok(mut guard) = tx.lock() {
                        if let Some(sender) = guard.take() {
                            let _ = sender.send(res);
                        }
                    }
                    let app_c = app_for_nav.clone();
                    tauri::async_runtime::spawn(async move {
                        if let Some(w) = app_c.get_webview_window("subscription-oauth-login") {
                            let _ = w.close();
                        }
                    });
                    return false;
                }
                // Only allow normal HTTPS pages (never file:/javascript:/intent: top-level navigation).
                url.scheme() == "https"
            })
            .build()
            .map_err(|e| {
                AiError::Config(format!("could not open subscription sign-in window: {e}"))
            })?;

    let _ = window.set_focus();

    let result = tokio::select! {
        r = &mut rx => r.unwrap_or(Err(AiError::Cancelled)),
        _ = async {
            loop {
                tokio::time::sleep(std::time::Duration::from_millis(500)).await;
                if app.get_webview_window(label).is_none() {
                    break;
                }
            }
        } => Err(AiError::Auth(
            "Sign-in window was closed before login completed".to_string(),
        )),
        _ = tokio::time::sleep(std::time::Duration::from_secs(300)) => {
            Err(AiError::Config(
                "Subscription sign-in timed out after 5 minutes".to_string(),
            ))
        }
    };

    if let Some(w) = app.get_webview_window(label) {
        let _ = w.close();
    }
    result
}
