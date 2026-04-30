# M9 开发日志：Packaging

## 范围

M9 聚焦 Rust rewrite 的可发布形态：

- Windows/macOS/Linux 打包入口
- Tauri app metadata
- desktop runtime logs directory
- crash logs
- signing hooks
- release checklist

## 本次实现

### App Metadata

`opend-desktop` 现在有统一 metadata 常量：

- `APP_NAME = OpenD`
- `APP_IDENTIFIER = dev.opend.desktop`
- `APP_DESCRIPTION = Local-first coding agent runtime`

`get_app_state` 返回：

- `app_name`
- `app_version`
- `app_identifier`
- `logs_dir`
- `crash_dir`

`tauri.conf.json` 增加了 desktop bundle metadata：

- `mainBinaryName`
- `category`
- `copyright`
- `shortDescription`
- `longDescription`

### Runtime Logs

Desktop backend 启动时会创建平台对应 runtime 路径：

- Windows: `%LOCALAPPDATA%\OpenD\logs`
- macOS: `~/Library/Logs/OpenD`
- Linux: `${XDG_STATE_HOME:-~/.local/state}/opend/logs`

可通过 `OPEND_DATA_DIR` 覆盖为开发/测试目录。

启动时会追加 `opend-desktop.log`，`list_logs` 会返回：

- app logs
- crash logs
- session event logs

### Crash Logs

Desktop backend 安装 panic hook，panic 时写入 crash report：

```text
crash-<epoch>.log
```

内容包括：

- app name
- identifier
- version
- timestamp
- panic location
- panic payload

### Build Scripts

新增：

- `scripts/build-release.ps1`
- `scripts/build-release.sh`
- `scripts/sign-artifact.ps1`

默认流程：

1. 安装 desktop UI dependencies
2. 构建 desktop UI
3. 运行 Rust workspace tests
4. 构建 CLI release binary
5. 构建 Tauri desktop bundle
6. 对可发布 artifact 执行 signing hook

签名配置：

- `OPEND_SIGNTOOL_THUMBPRINT`
- `OPEND_SIGNTOOL_TIMESTAMP_URL`
- `OPEND_SIGNING_COMMAND`

### CI Packaging Workflow

新增 `.github/workflows/dowill-packaging.yml`：

- Windows
- macOS
- Linux

Linux job 会安装 Tauri 所需 WebKit/appindicator/rsvg/patchelf 依赖。

### Release Checklist

新增：

- `docs/release-checklist.md`

覆盖版本、构建、artifact、日志、crash、签名和发布门禁。

## 验证

当前环境缺少本地 Rust/Cargo：

```text
cargo: The term 'cargo' is not recognized
```

desktop UI 尚未安装依赖，直接 build 会失败：

```text
'tsc' is not recognized
```

因此本次只完成代码和脚本落地，待安装 Rust toolchain 与 npm dependencies 后执行：

```powershell
cd doWill
.\scripts\build-release.ps1
```

## M9 剩余建议

- 补真实 `.ico` / `.icns` / PNG icon 产物，并写入 `bundle.icon`。
- 在 CI release job 中生成 checksum。
- 如果正式发布 macOS，需要接入 notarization。
- Windows 正式发布前确认 Authenticode certificate 与 timestamp server。
