# M2 开发日志：Config + Credentials + Logging

日期：2026-04-30

## 目标

按迁移文档推进 M2：

- config loading
- env overrides
- project config
- credential store trait
- env credential store
- keychain 预留或实现
- tracing setup

验收重点：

- Rust app 可以加载旧项目等价配置。
- API key 不进入普通日志。

## 环境处理

初始环境缺少 Rust 工具链：

- `cargo` 不可用
- `rustc` 不可用
- `rustfmt` 不可用
- `rustup` 不可用

处理过程：

- 通过 `winget` 安装 `Rustlang.Rustup`。
- 修复 rustup 半安装状态，补齐 `rustc` 和 `rustfmt`。
- 执行 `rustup update stable`，让 `cargo/rustc/std/rustfmt` 版本一致。
- 当前 MSVC toolchain 因缺少 `link.exe` 无法链接 build script。
- 通过 `winget` 安装 WinLibs/MinGW。
- 安装 `stable-x86_64-pc-windows-gnu`，用于当前仓库验证。

当前可用版本：

```text
cargo 1.95.0
rustc 1.95.0
rustfmt 1.9.0-stable
```

## 已完成

### opend-config

补齐旧 Python 配置模型的 Rust 等价基础结构：

- `AppConfig`
- `ModelConfig`
- `PermissionConfig`
- `ContextConfig`
- `SessionConfig`
- `HookConfig`
- `TrimStrategy`
- `StorageBackend`

配置加载行为：

- 默认值作为基础。
- 支持全局配置：`~/.opend/config.yaml`
- 支持项目配置：`<project>/.opend/config.yaml`
- 支持环境变量覆盖：`OPEND_` 前缀，双下划线表示层级。
- 支持 `OPEND_MODEL=<model>` 兼容简写。
- 支持 YAML，保留 TOML 解析能力。
- 使用 deep merge，项目/环境变量的部分配置不会覆盖未指定的嵌套默认值。

安全处理：

- `OPEND_MODEL__API_KEY` 不写入 `AppConfig`，避免配置打印和日志泄露 secret。
- API key 交给 credentials 层读取。

### opend-credentials

完善 credential store：

- `CredentialStore`
- `CredentialScope`
- `Credential`
- `EnvCredentialStore`
- `KeychainCredentialStore` 预留

环境变量映射：

- OpenAI-compatible：`OPEND_MODEL__API_KEY`、`OPENAI_API_KEY`
- Anthropic：`ANTHROPIC_API_KEY`
- Gemini/Google：`GEMINI_API_KEY`、`GOOGLE_API_KEY`
- OpenRouter：`OPENROUTER_API_KEY`
- Azure OpenAI：`AZURE_OPENAI_API_KEY`

安全处理：

- `Credential` 自定义 `Debug`，只显示 `[REDACTED]`。
- CLI 输出 credential 状态时只输出 `[REDACTED]` 或 `missing`。

### opend-cli

CLI 已接入 M2 基础能力：

- 使用 `ConfigLoader::load()` 加载配置。
- 支持 `--project` 影响项目配置路径。
- CLI 参数 `--model`、`--permission` 可覆盖加载后的配置。
- 初始化 `tracing_subscriber`。
- `opend version` 输出版本、模型、权限模式、credential 状态。
- `opend config --list` 输出基础配置，不输出 API key。

## 测试

新增或覆盖：

- YAML 项目配置解析。
- deep merge 保留嵌套默认值。
- credential Debug 脱敏。
- M1 protocol golden tests 继续通过。

验证命令：

```powershell
cargo +stable-x86_64-pc-windows-gnu fmt --all
cargo +stable-x86_64-pc-windows-gnu check --workspace
cargo +stable-x86_64-pc-windows-gnu test --workspace
cargo +stable-x86_64-pc-windows-gnu run -p opend-cli -- version
cargo +stable-x86_64-pc-windows-gnu run -p opend-cli -- config --list
```

结果：

- `cargo fmt` 通过
- `cargo check --workspace` 通过
- `cargo test --workspace` 通过，6 个测试通过
- CLI 可启动并打印版本/config

## 剩余事项

M2 后续可以继续扩展：

- 配置写入能力，对齐旧版 `ConfigLoader.set()`。
- keychain 真实实现。
- 日志文件输出目录和 rolling policy。
- 更完整的 config schema/golden tests。

