#!/usr/bin/env bash
# TELA Studio Linux 无头 WebUI 服务编译与部署脚本（适用于仙宫云 / Ubuntu 22.04+ 容器）
# 用法：在仓库根目录执行 `bash scripts/build-web-linux.sh [/root/tela-studio]`
set -euo pipefail

TARGET_ROOT="${1:-/root/tela-studio}"
REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"

echo "[1/3] 构建前端静态资源 (dist/) ..."
if command -v pnpm >/dev/null 2>&1; then
  (cd "$REPO_ROOT" && pnpm build)
elif [ ! -f "$REPO_ROOT/dist/index.html" ]; then
  echo "错误：未安装 pnpm 且仓库中不存在已构建的 dist/index.html，请先在开发机运行 pnpm build。" >&2
  exit 1
fi

echo "[2/3] 编译无头 Rust WebUI 后端 (tela-studio-web) ..."
(cd "$REPO_ROOT/src-tauri" && cargo build --release --no-default-features --features web --bin tela-studio-web)

echo "[3/3] 同步产物到 $TARGET_ROOT ..."
mkdir -p "$TARGET_ROOT/bin" "$TARGET_ROOT/web"
cp -f "$REPO_ROOT/src-tauri/target/release/tela-studio-web" "$TARGET_ROOT/bin/tela-studio-web"
chmod +x "$TARGET_ROOT/bin/tela-studio-web"
rm -rf "$TARGET_ROOT/web/"*
cp -a "$REPO_ROOT/dist/." "$TARGET_ROOT/web/"
if [ -f "$REPO_ROOT/src-tauri/icons/icon.png" ]; then
  cp -f "$REPO_ROOT/src-tauri/icons/icon.png" "$TARGET_ROOT/web/icon.png"
fi

echo "完成！可使用 /scripts/start.d/tela-studio.sh 或 $TARGET_ROOT/start-webui.sh 启动 WebUI。"
