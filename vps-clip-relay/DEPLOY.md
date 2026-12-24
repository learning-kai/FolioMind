# FolioMind Mobile Clip Relay 部署与手机配置指南

本服务采用**双端口隔离架构**：
- `127.0.0.1:8765`：仅供 Caddy 反代公网接收（只暴露 `POST /v1/inbox` 和 `GET /health`）
- `<TAILSCALE_IP>:8766`：仅绑定 Tailscale 内网网卡，供 Windows 本地 FolioMind 定时拉取队列、下载图片与确认清理

## 1. VPS 一键部署（Docker Compose）

将 `vps-clip-relay/` 目录上传到 VPS（例如 `/opt/foliomind-clip-relay`），创建 `.env`：

```bash
cd /opt/foliomind-clip-relay
cat > .env << 'EOF'
TAILSCALE_IP=<你的 VPS Tailscale IP>
CLIP_INBOX_TOKEN=<请替换为你自己生成的随机32位密钥>
EOF

docker compose up -d --build
```

接着将 `Caddyfile.snippet` 追加到 `/etc/caddy/Caddyfile` 并重载 Caddy（确认 DNS 已为子域名配置 A 记录）：

```bash
caddy validate --config /etc/caddy/Caddyfile
systemctl reload caddy
```

## 2. 手机端一键分享配置

### iOS（系统自带「快捷指令」）
1. 新建快捷指令，命名为「收藏到 FolioMind」。
2. 点底部信息图标，开启 **「在共享表单中显示」**，接收类型选 `URL、文本`。
3. （可选）添加「请求输入（文本）」，提示语写 `补一句批注（可留空）`。
4. 添加 **「获取 URL 内容」**：
   - URL：`https://<你的剪藏域名>/v1/inbox`
   - 方法：`POST`
   - 头部：`Authorization` = `Bearer <你的 CLIP_INBOX_TOKEN>`
   - 请求体（JSON）：
     - `raw_text` = `快捷指令输入`
     - `note` = `提供的输入`（如有第 3 步）
     - `source` = `ios_shortcut`
5. 添加「显示通知」：`已发送到 FolioMind 队列`。

### Android（HTTP Shortcuts，开源免费）
1. 安装 **HTTP Shortcuts**，新建一个 `POST` 快捷方式，勾选 **「出现在系统分享菜单」**。
2. URL 填 `https://<你的剪藏域名>/v1/inbox`，Header 加 `Authorization: Bearer <你的 CLIP_INBOX_TOKEN>`。
3. Body 选 `Custom Text (application/json)`：
   ```json
   {"raw_text": "{shared_text}", "source": "android_share"}
   ```
   （其中 `{shared_text}` 绑定到 HTTP Shortcuts 的 Share Text 变量）。

## 3. Windows 本地 FolioMind 配置
1. 打开 FolioMind → **引擎设置** → 找到 **「手机一键剪藏中转（Remote Clip Relay）」**。
2. 填入 **VPS 内网同步地址**：`http://<VPS-Tailscale-IP>:8766` 和相同的 **Bearer Token**。
3. 点击 **测试连接** 确认状态正常，勾选 **启用后台定时拉取手机收藏** 并保存即可。
