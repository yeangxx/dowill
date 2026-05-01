# ADR 0002: Session Store JSON 默认与 SQLite 实验边界

## 状态

已接受，适用于 v1 beta。

## 背景

M22 增加了 session history、checkpoint、event log、bundle export/import。当前 JSON session store 已经是用户可见数据格式，CLI/Desktop 依赖它完成恢复、迁移和手工排障。

## 决策

- v1 默认 session store 继续使用 JSON 文件与 JSONL event log。
- SQLite 仅作为后续实验边界，不在 v1 beta 中成为默认 store。
- bundle export/import 使用 `schema_version=1` JSON，作为跨 store 迁移和调试格式。
- 任何 SQLite 实验必须先实现与 JSON bundle 的双向转换测试。
- Desktop `open_project` 必须按当前 config 重建 store，不缓存旧项目的 `session.save_dir`。

## 影响

- 现有 session 文件保持兼容。
- 发布包不引入 SQLite runtime 依赖。
- 后续可在 `session.storage=sqlite` 下做显式实验，不影响默认行为。
