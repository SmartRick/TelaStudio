//! 跨运行时事件推送抽象：
//! - 桌面端（desktop feature）：转发至 Tauri `AppHandle::emit`
//! - 云端 WebUI（web feature）：转发至 Tokio broadcast 通道供 `/api/events` SSE 实时推送

use serde::Serialize;
use serde_json::Value;
use tokio::sync::broadcast;

#[derive(Debug, Clone, Serialize)]
pub struct AppEventMessage {
    pub event: String,
    pub payload: Value,
}

#[derive(Clone)]
pub struct AppEventSink {
    #[cfg(feature = "desktop")]
    tauri_app: Option<tauri::AppHandle>,
    bus: Option<broadcast::Sender<AppEventMessage>>,
}

impl AppEventSink {
    #[cfg(feature = "desktop")]
    pub fn from_tauri(app: tauri::AppHandle) -> Self {
        Self {
            tauri_app: Some(app),
            bus: None,
        }
    }

    pub fn from_broadcast(tx: broadcast::Sender<AppEventMessage>) -> Self {
        Self {
            #[cfg(feature = "desktop")]
            tauri_app: None,
            bus: Some(tx),
        }
    }

    pub fn noop() -> Self {
        Self {
            #[cfg(feature = "desktop")]
            tauri_app: None,
            bus: None,
        }
    }

    pub fn emit<T: Serialize>(&self, event: &str, payload: T) {
        #[cfg(feature = "desktop")]
        if let Some(app) = &self.tauri_app {
            use tauri::Emitter;
            let _ = app.emit(event, &payload);
        }
        if let Some(tx) = &self.bus {
            if let Ok(val) = serde_json::to_value(&payload) {
                let _ = tx.send(AppEventMessage {
                    event: event.to_string(),
                    payload: val,
                });
            }
        }
    }
}
