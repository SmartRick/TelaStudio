//! TELA Studio 无头 WebUI 二进制入口（主逻辑位于 `tela_studio_lib::web`）

#[tokio::main]
async fn main() {
    tela_studio_lib::web::run_server().await;
}
