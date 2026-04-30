# M3 开发日志：Tools

日期：2026-04-30

## 目标

按迁移文档推进 M3：

- built-in tool registry
- 8 个核心工具
- path safety
- `.opendignore`
- output truncation
- command execution policy

验收重点：

- 每个旧工具都有 Rust 等价测试。
- 安全性不低于旧 Python。

## 已完成

### opend-tools

新增 `opend-tools` crate，并加入 workspace。

第一版包含：

- `BuiltInToolRegistry`
- `ToolRuntimeConfig`
- `PathValidator`
- `OpenDIgnore`
- 8 个核心工具入口

`BuiltInToolRegistry` 实现了 `opend-core::ToolRegistry`，后续可直接接入 core runtime。

### 8 个核心工具

已实现：

- `read_file`
- `list_directory`
- `find_files`
- `search_files`
- `show_diff`
- `edit_file`
- `apply_patch`
- `run_command`

当前实现边界：

- `read_file` 支持行范围、文件大小限制、输出行数截断。
- `list_directory` 支持递归、最大条数、忽略目录过滤。
- `find_files` 支持 glob-like 匹配和 `.opendignore` 过滤。
- `search_files` 支持 regex 搜索、include glob、最大结果数。
- `show_diff` 返回 unified diff 和统计信息。
- `edit_file` 使用精确文本替换，写入前后记录 SHA-256 hash 和 diff。
- `apply_patch` 支持简单 unified diff hunk 的精确应用，写入前后记录 SHA-256 hash 和 diff。
- `run_command` 默认使用非 shell 模式，`shell=true` 时才显式进入 shell。

### Path Safety

路径安全策略：

- 默认所有路径解析到 project root 下。
- 默认禁止越出 project root。
- 对不存在文件使用父目录 canonicalize，仍能阻止 `..` 越界。
- `.opendignore` 默认生效。
- ignored 文件默认不可读。

默认 ignore 规则包含：

- `.git/`
- `__pycache__/`
- `node_modules/`
- `.opend/`
- `target/`
- `*.pyc`
- `.env`

### Command Policy

`run_command` 当前策略：

- command 可为字符串或字符串数组。
- 默认非 shell 模式。
- `shell=true` 才使用 `cmd /C` 或 `sh -c`。
- cwd 默认 project root。
- cwd 不能越出 project root。
- 记录 stdout、stderr、exit code、timeout、truncated。
- stdout/stderr 超长会截断。
- 危险命令模式会被拒绝。

默认拒绝模式包含：

- `rm -rf /`
- `rm -rf ~`
- `sudo rm`
- `mkfs`
- `dd if=`
- `del /f /s /q`
- `format `

### File Change Metadata

写文件工具会返回 `ToolResult.file_changes`：

- `change_id`
- path
- before hash
- after hash
- diff

这为后续 M4 checkpoint/undo 接入预留了基础数据。

## 测试

新增 `opend-tools` 单元测试，覆盖：

- ignored 文件读取被阻止。
- 路径遍历被阻止。
- `edit_file` 写入并记录 hash/diff。
- `apply_patch` 写入并记录 hash/diff。
- `list_directory` 跳过 ignored 目录。
- `find_files` 按模式查找。
- `search_files` 按 regex 搜索。
- `show_diff` 输出变更。
- `run_command` 非 shell 模式捕获 stdout/exit code。

验证命令：

```powershell
cargo +stable-x86_64-pc-windows-gnu fmt --all
cargo +stable-x86_64-pc-windows-gnu check --workspace
cargo +stable-x86_64-pc-windows-gnu test -p opend-tools
cargo +stable-x86_64-pc-windows-gnu test --workspace
```

结果：

- `opend-tools` 8 个测试通过。
- `cargo check --workspace` 通过。
- `cargo test --workspace` 通过，当前 workspace 共 14 个测试通过。

## 当前限制

第一版 `apply_patch` 支持简单 unified diff 精确匹配，尚未实现旧 Python 中的模糊匹配和复杂冲突恢复。

第一版 diff 生成能满足协议和测试需要，但后续可替换为更完整的 diff/hunk 实现。

## 后续进入 M4 前建议

- 将 `file_changes` 和 M4 checkpoint store 打通。
- 为 command timeout/deny 失败路径增加更多测试。
- 将 `PathValidator` 的策略对象化，避免后续安全策略散落。
