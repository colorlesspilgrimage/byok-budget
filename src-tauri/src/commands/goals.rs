use tauri::State;

use crate::ledger::goals::{compute_goal_views, create_goal, delete_goal, update_goal};
use crate::plaid::types::{CreateSavingsGoalInput, SavingsGoalView, UpdateSavingsGoalInput};
use crate::state::AppState;

use super::core::CommandError;

pub async fn get_savings_goals_inner(
    state: &AppState,
    budget_id: &str,
    include_archived: bool,
    month: Option<&str>,
) -> Result<Vec<SavingsGoalView>, CommandError> {
    Ok(compute_goal_views(state.db.pool(), budget_id, include_archived, month).await?)
}

pub async fn create_savings_goal_inner(
    state: &AppState,
    input: &CreateSavingsGoalInput,
) -> Result<SavingsGoalView, CommandError> {
    Ok(create_goal(state.db.pool(), input).await?)
}

pub async fn update_savings_goal_inner(
    state: &AppState,
    goal_id: &str,
    input: &UpdateSavingsGoalInput,
) -> Result<SavingsGoalView, CommandError> {
    Ok(update_goal(state.db.pool(), goal_id, input).await?)
}

pub async fn archive_savings_goal_inner(
    state: &AppState,
    goal_id: &str,
    archived: bool,
) -> Result<SavingsGoalView, CommandError> {
    Ok(update_goal(
        state.db.pool(),
        goal_id,
        &UpdateSavingsGoalInput {
            is_archived: Some(archived),
            ..Default::default()
        },
    )
    .await?)
}

pub async fn delete_savings_goal_inner(
    state: &AppState,
    goal_id: &str,
) -> Result<(), CommandError> {
    Ok(delete_goal(state.db.pool(), goal_id).await?)
}

#[tauri::command]
pub async fn get_savings_goals(
    budget_id: String,
    include_archived: Option<bool>,
    month: Option<String>,
    state: State<'_, AppState>,
) -> Result<Vec<SavingsGoalView>, CommandError> {
    get_savings_goals_inner(
        &state,
        &budget_id,
        include_archived.unwrap_or(false),
        month.as_deref(),
    )
    .await
}

#[tauri::command]
pub async fn create_savings_goal(
    input: CreateSavingsGoalInput,
    state: State<'_, AppState>,
) -> Result<SavingsGoalView, CommandError> {
    create_savings_goal_inner(&state, &input).await
}

#[tauri::command]
pub async fn update_savings_goal(
    goal_id: String,
    input: UpdateSavingsGoalInput,
    state: State<'_, AppState>,
) -> Result<SavingsGoalView, CommandError> {
    update_savings_goal_inner(&state, &goal_id, &input).await
}

#[tauri::command]
pub async fn archive_savings_goal(
    goal_id: String,
    archived: bool,
    state: State<'_, AppState>,
) -> Result<SavingsGoalView, CommandError> {
    archive_savings_goal_inner(&state, &goal_id, archived).await
}

#[tauri::command]
pub async fn delete_savings_goal(
    goal_id: String,
    state: State<'_, AppState>,
) -> Result<(), CommandError> {
    delete_savings_goal_inner(&state, &goal_id).await
}
