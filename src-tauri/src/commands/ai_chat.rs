//! Tauri command surface for M4 AI budget planner, proposals, and conversational chat.

use std::sync::Arc;

use tauri::ipc::Channel;
use tauri::State;
use tokio_util::sync::CancellationToken;

use crate::ai::budget_plan::{
    fit_budget_plan_proposal_inner, generate_budget_plan_inner, AllocationItemInput,
    BudgetPlanPreview,
};
use crate::ai::call::AiGatewayContext;
use crate::ai::chat::{
    delete_conversation_inner, get_messages_inner, list_conversations_inner,
    rename_conversation_inner, run_chat_turn, ChatEvent, ChatMessageView, ConversationView,
    SendChatInput,
};
use crate::ai::proposals::{
    apply_ai_proposal_inner, create_proposal_inner, get_ai_proposal_inner, list_ai_proposals_inner,
    rebase_ai_proposal_inner, reject_ai_proposal_inner, AiProposalView,
};
use crate::state::AppState;

use super::core::CommandError;

#[tauri::command]
pub async fn ai_generate_budget_plan(
    state: State<'_, AppState>,
    budget_id: String,
    month: String,
    user_notes: Option<String>,
    reserve_minor: Option<i64>,
) -> Result<BudgetPlanPreview, CommandError> {
    let ctx = AiGatewayContext {
        jobs: Some(state.jobs.clone()),
        ..Default::default()
    };
    let secrets = state.secrets.shared_store();
    let preview = generate_budget_plan_inner(
        state.db.pool(),
        secrets.as_ref(),
        &budget_id,
        &month,
        user_notes,
        reserve_minor,
        &ctx,
        CancellationToken::new(),
    )
    .await?;
    Ok(preview)
}

#[tauri::command]
pub async fn ai_fit_budget_plan_proposal(
    state: State<'_, AppState>,
    proposal_id: String,
    items: Vec<AllocationItemInput>,
    reserve_minor: Option<i64>,
) -> Result<BudgetPlanPreview, CommandError> {
    Ok(fit_budget_plan_proposal_inner(state.db.pool(), &proposal_id, items, reserve_minor).await?)
}

#[tauri::command]
pub async fn ai_list_proposals(
    state: State<'_, AppState>,
    budget_id: String,
    status: Option<String>,
) -> Result<Vec<AiProposalView>, CommandError> {
    Ok(list_ai_proposals_inner(state.db.pool(), &budget_id, status.as_deref(), Some(100)).await?)
}

#[tauri::command]
pub async fn ai_get_proposal(
    state: State<'_, AppState>,
    proposal_id: String,
) -> Result<AiProposalView, CommandError> {
    Ok(get_ai_proposal_inner(state.db.pool(), &proposal_id).await?)
}

#[tauri::command]
pub async fn ai_apply_proposal(
    state: State<'_, AppState>,
    proposal_id: String,
) -> Result<AiProposalView, CommandError> {
    Ok(apply_ai_proposal_inner(state.db.pool(), &proposal_id).await?)
}

#[tauri::command]
pub async fn ai_reject_proposal(
    state: State<'_, AppState>,
    proposal_id: String,
) -> Result<AiProposalView, CommandError> {
    Ok(reject_ai_proposal_inner(state.db.pool(), &proposal_id).await?)
}

#[tauri::command]
pub async fn ai_rebase_proposal(
    state: State<'_, AppState>,
    proposal_id: String,
) -> Result<AiProposalView, CommandError> {
    Ok(rebase_ai_proposal_inner(state.db.pool(), &proposal_id).await?)
}

/// Manual proposal creation (used by trusted UI flows/tests; model tools only use propose_* tools).
#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn ai_create_proposal(
    state: State<'_, AppState>,
    budget_id: String,
    kind: String,
    title: String,
    rationale: String,
    payload: serde_json::Value,
    preview_diff: serde_json::Value,
) -> Result<AiProposalView, CommandError> {
    Ok(create_proposal_inner(
        state.db.pool(),
        &budget_id,
        &kind,
        &title,
        &rationale,
        &payload,
        &preview_diff,
        "ai_proposal",
    )
    .await?)
}

#[tauri::command]
pub async fn ai_chat_send(
    state: State<'_, AppState>,
    mut input: SendChatInput,
    on_event: Channel<ChatEvent>,
) -> Result<String, CommandError> {
    if input.request_id.trim().is_empty() {
        input.request_id = crate::ledger::new_id();
    }
    let request_id = input.request_id.clone();
    let token = CancellationToken::new();
    {
        let mut map = state
            .chat_cancels
            .lock()
            .map_err(|_| CommandError::new("internal_error", "chat lock poisoned"))?;
        map.insert(request_id.clone(), token.clone());
    }

    let pool = state.db.pool().clone();
    let secrets = state.secrets.shared_store();
    let jobs = state.jobs.clone();
    let cancels = Arc::clone(&state.chat_cancels);
    let rid_for_cleanup = request_id.clone();

    tauri::async_runtime::spawn(async move {
        let ctx = AiGatewayContext {
            jobs: Some(jobs),
            ..Default::default()
        };
        let cb: Arc<dyn Fn(ChatEvent) + Send + Sync> = Arc::new(move |ev: ChatEvent| {
            let _ = on_event.send(ev);
        });
        let _ = run_chat_turn(&pool, secrets.as_ref(), &input, &ctx, token, cb).await;
        if let Ok(mut map) = cancels.lock() {
            map.remove(&rid_for_cleanup);
        }
    });

    Ok(request_id)
}

#[tauri::command]
pub async fn ai_chat_cancel(
    state: State<'_, AppState>,
    request_id: String,
) -> Result<(), CommandError> {
    if let Ok(map) = state.chat_cancels.lock() {
        if let Some(token) = map.get(&request_id) {
            token.cancel();
        }
    }
    Ok(())
}

#[tauri::command]
pub async fn ai_chat_list_conversations(
    state: State<'_, AppState>,
    budget_id: String,
) -> Result<Vec<ConversationView>, CommandError> {
    Ok(list_conversations_inner(state.db.pool(), &budget_id).await?)
}

#[tauri::command]
pub async fn ai_chat_get_messages(
    state: State<'_, AppState>,
    conversation_id: String,
) -> Result<Vec<ChatMessageView>, CommandError> {
    Ok(get_messages_inner(state.db.pool(), &conversation_id).await?)
}

#[tauri::command]
pub async fn ai_chat_delete_conversation(
    state: State<'_, AppState>,
    conversation_id: String,
) -> Result<(), CommandError> {
    Ok(delete_conversation_inner(state.db.pool(), &conversation_id).await?)
}

#[tauri::command]
pub async fn ai_chat_rename_conversation(
    state: State<'_, AppState>,
    conversation_id: String,
    title: String,
) -> Result<(), CommandError> {
    Ok(rename_conversation_inner(state.db.pool(), &conversation_id, &title).await?)
}
