//! 模型套餐查询、单文件/整包下载、取消下载、安全删除与本地模型存储统计命令

use crate::commands::AppState;
use crate::error::AppResult;
use crate::models::{
    build_model_packs, compute_models_storage, delete_local_model_file, ModelPackInfo,
    ModelsStorageSummary,
};
use crate::tela::doctor;

pub async fn list_model_packs(state: &AppState) -> AppResult<Vec<ModelPackInfo>> {
    let cfg = state.config.read().await.clone();
    let doc = doctor::run_doctor(&state.paths, &cfg).await.ok();
    let rec_id = doc
        .as_ref()
        .map(|d| d.recommendation.recommended_pack_id.as_str())
        .unwrap_or("video_core_int4");
    Ok(build_model_packs(&state.paths, &cfg, rec_id))
}

pub async fn download_model_pack(state: &AppState, pack_id: String) -> AppResult<()> {
    let cfg = state.config.read().await.clone();
    let doc = doctor::run_doctor(&state.paths, &cfg).await.ok();
    let rec_id = doc
        .as_ref()
        .map(|d| d.recommendation.recommended_pack_id.as_str())
        .unwrap_or("video_core_int4");
    state
        .downloader
        .download_pack(&state.events, &state.paths, &cfg, &pack_id, rec_id)
        .await
}

pub async fn download_model_file(
    state: &AppState,
    pack_id: String,
    file_id: String,
) -> AppResult<()> {
    let cfg = state.config.read().await.clone();
    let doc = doctor::run_doctor(&state.paths, &cfg).await.ok();
    let rec_id = doc
        .as_ref()
        .map(|d| d.recommendation.recommended_pack_id.as_str())
        .unwrap_or("video_core_int4");
    state
        .downloader
        .download_pack_file(
            &state.events,
            &state.paths,
            &cfg,
            &pack_id,
            &file_id,
            rec_id,
        )
        .await
}

pub async fn cancel_model_download(state: &AppState, pack_id: String) -> AppResult<()> {
    state.downloader.cancel(&pack_id).await;
    Ok(())
}

pub async fn delete_model_file(state: &AppState, dest_rel: String) -> AppResult<()> {
    delete_local_model_file(&state.paths, &dest_rel)
}

pub async fn get_models_storage_summary(state: &AppState) -> AppResult<ModelsStorageSummary> {
    let cfg = state.config.read().await.clone();
    Ok(compute_models_storage(&state.paths, &cfg))
}

