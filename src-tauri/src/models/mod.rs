//! 模型目录、断点续传下载器与本地存储管理

pub mod catalog;
pub mod downloader;
pub mod storage;

#[cfg(test)]
mod tests;

/// 兼容旧版 crate::models::manager::* 导入路径的统一重导出门面
pub mod manager {
    pub use super::catalog::{build_model_packs, ModelFileSpec, ModelPackInfo};
    pub use super::downloader::{DownloadProgressEvent, ModelDownloadManager};
    pub use super::storage::{
        compute_models_storage, delete_local_model_file, ModelsStorageSummary,
    };
}

pub use catalog::{build_model_packs, ModelFileSpec, ModelPackInfo};
pub use downloader::{DownloadProgressEvent, ModelDownloadManager};
pub use storage::{compute_models_storage, delete_local_model_file, ModelsStorageSummary};