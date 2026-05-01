# ADR 0001：配置解析、Profile 与凭据优先级

日期：2026-05-01

## 状态

Accepted

## 背景

M20 要求 OpenD 的配置从“可填写”收口为“可信生效”。CLI、Desktop 和 core runtime 必须共享同一套解析结果，避免用户看到的 `model`、`temperature`、`max_tokens`、工具限制和权限策略与实际运行行为不一致。

## 决策

1. `opend-config` 是配置解析的唯一入口。CLI 和 Desktop 都通过 `ConfigLoader::load(Some(project_path))` 获取 `AppConfig`，不得在入口层复制 YAML/env/profile 合并逻辑。
2. 配置合并顺序固定为：默认值、全局 `~/.opend/config.yaml`、项目级 `<project>/.opend/config.yaml`、环境变量 `OPEND_*`。后者覆盖前者。
3. `model.active_profile` 只选择 `model.profiles` 中的一个 profile。运行时使用 `ModelConfig::resolved()` 后的结果，profile 字段优先于顶层 `model` 字段。
4. 凭据优先级在 M21 后固定为：系统 keychain、环境凭据 store、profile 或 legacy 配置中的 `api_key`、空字符串 fallback。
5. `model.api_key` 和 profile `api_key` 只用于兼容，不参与序列化输出。`doctor` 可以展示 credential source，但不得打印 secret。
6. `context.max_file_size`、`context.max_output_lines` 和 `permissions.denied_commands` 必须注入 `ToolRuntimeConfig`，由 CLI/Desktop 共享同一 helper 语义。
7. 暂未实现或实验字段必须在 `doctor` 或文档中标记为 ignored/experimental，不能长期保留“看似可配置但不生效”的字段。

## 错误输出

M20 起定义协议级 `ErrorCode` 和 `ErrorEnvelope`。CLI 退出错误和 Desktop IPC 错误逐步改为稳定 envelope：

```json
{
  "code": "invalid_input",
  "message": "unknown config key: model.missing"
}
```

runtime `error` 事件保留旧的 `error` 字符串字段，并追加可选 `envelope`，保证现有日志和 UI 消费者向后兼容。

## 影响

- CLI、Desktop、core runtime 的配置输入必须从 `AppConfig` 或 `ResolvedModelConfig` 读取。
- 新增配置字段时，必须同步 runtime 注入点、`doctor` 展示策略和测试。
- 新增对外错误路径时，优先返回 `ErrorEnvelope`，并从现有 `ErrorCode` 中选择最接近的稳定分类。

## 后续

- M21 已将凭据 store 从 env fallback 扩展到 keychain；后续需要增加删除/轮换凭据命令。
- M24 将 Desktop UI 的 IPC client 类型化，使 `ErrorEnvelope` 成为前端统一错误展示输入。
