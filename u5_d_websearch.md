# U5 Web Search Engine 开发记录

本文档是后续改造互联网搜索能力的开发基线。目标不是在现有 `web_search` 上继续补零散参数，而是把 Web 搜索升级为 Agent 可依赖的独立检索引擎：可降级、可观测、可缓存、可控 token、可返回证据，而不是把一堆网页原文直接交给模型。

当前用户侧已暴露的问题包括：

- `web_explore - invalid or unsupported url:`：坏 URL、空 URL 或搜索结果清洗失败会中断整个探索。
- `request timed out after 15000 ms`：默认 15 秒静态 HTTP 抓取对慢站点、反爬站点、中文商业站、动态页面不够可靠。
- 搜到内容太多导致 AI 调用失败：工具输出缺少 evidence budget 和 token budget，原始网页或大量候选结果容易污染模型上下文。
- 当前实现强依赖 DuckDuckGo HTML 页面解析，稳定性不适合作为生产级 Agent 检索底座。

后续开发应按本文档推进。除非产品目标变化，不建议再让模型直接负责编排“搜一下、打开几个网页、再自己筛选”的过程。模型应该调用一个稳定的 `web_research` 能力，搜索引擎内部完成 query planning、provider fanout、抓取、清洗、排序、证据裁剪和错误降级。

## 1. 当前实现事实

### 1.1 工具边界

当前 Web 能力集中在：

- `crates/opend-tools/src/internal/web/search.rs`
- `crates/opend-tools/src/internal/web/tool.rs`
- `crates/opend-tools/src/internal/web/client.rs`
- `crates/opend-tools/src/internal/web/parse.rs`
- `crates/opend-tools/src/internal/web/score.rs`
- `crates/opend-tools/src/internal/web/state.rs`

工具注册与 schema 在 `crates/opend-tools/src/internal.rs` 的 `core_tool_definitions()` 中，执行路由在 `BuiltInToolRegistry::execute_named_with_cancellation()` 中。

现有工具：

- `web_search`：搜索候选网页。
- `web_open_page`：打开静态网页并解析标题、正文、heading、code block、table、links。
- `web_extract_links`：打开网页后提取链接，可按 task 相关性排序。
- `web_explore`：从 `start_url` 或 `query` 开始，按页面数和深度预算探索。
- `web_extract_api_spec`：从 OpenAPI/Swagger 或 API 文档页抽取接口信息。

### 1.2 当前搜索实现

`web_search` 当前请求 `https://duckduckgo.com/html/?q=...`，再用 CSS selector 解析 HTML 搜索结果。这个策略适合 MVP，但不适合长期生产使用：

- HTML 结构不稳定。
- 无 SLA、无正式 full-search API 语义。
- 被限流、超时、地区差异、反爬时缺少可控错误类型。
- 对中文商业 query、实时价格套餐、动态页面依赖较强的任务不稳定。

### 1.3 当前抓取实现

`WebClient` 是静态 HTTP client：

- 支持 HTTP/HTTPS。
- 固定 user agent。
- 最多 8 次 redirect。
- 默认 timeout 15 秒。
- 默认 response body 上限 2 MiB。
- 对单 host 做简单 rate limit。
- 对 429 和 5xx 做有限重试。

问题：

- 不支持 JS 渲染。
- 不支持 robots/站点策略配置。
- 不区分 DNS、TLS、timeout、too large、unsupported content、parse empty 等错误类型。
- 页面失败倾向于返回失败，而不是 partial success。
- URL normalization 过于薄弱，空 URL 或坏 URL 可能污染探索队列。

### 1.4 当前输出问题

当前工具结果虽然带 metadata，但还不是面向 Agent 的检索结果包：

- `web_search` 返回候选 URL，仍要求模型自己判断下一步。
- `web_explore` 可能返回 visited、queued、sources、facts、inferences、site_graph、api_specs，但缺少严格 token budget。
- evidence 生成依赖简单关键词句子切分，中文、长网页、价格表、动态内容、表格类页面效果有限。
- 没有稳定的 source handle，后续打开、引用、回放不够方便。

## 2. 外部策略调研结论

### 2.1 不建议自建全网搜索索引作为第一阶段目标

真正的全网搜索需要 crawler、索引、排序、反作弊、去重、更新策略、地域语言策略、反爬处理和长期运维。对当前 Agent 项目来说，第一目标应该是“高质量搜索编排引擎”，而不是从零构建全网搜索基础设施。

可在后续把访问过的网页、官方文档、常见 API 文档沉淀成本地索引，但它应该是增量增强，不是替代通用 Web 搜索 provider。

### 2.2 推荐组合

第一阶段推荐 provider 组合：

- Brave Search API：稳定 SERP provider，适合通用网页候选、语言/地区/freshness/site 查询。
- Tavily：面向 AI Agent 的搜索结果与内容提取，适合快速拿可用答案线索。
- Exa：神经搜索和内容获取，适合语义查询、技术资料、博客、文档类搜索。
- Firecrawl：搜索、抓取、清洗、Markdown 输出，适合网页读取和复杂站点抽取。
- SearXNG：自托管 metasearch fallback，适合用户不想依赖单一商业 API 时使用。
- Crawl4AI：可作为浏览器/动态网页解析 fallback，适合 LLM-friendly Markdown extraction。

注意：Bing Web Search API 已退役，微软推荐 Grounding with Bing Search。后续如接微软能力，应按新的 Azure Grounding with Bing Search 做 provider，而不是旧 Bing Web Search API。

### 2.3 市面共通设计

成熟搜索/Agent 检索能力通常具备：

- Query planning：复杂问题拆成短 query，识别官方来源、时间范围、语言地区、site restriction。
- Multi-provider fanout：多个搜索源并发，单点失败不影响整体结果。
- URL normalization + dedupe：去 tracking 参数、canonical、同域去重、坏 URL 跳过。
- Fetch pipeline：HTTP fast path，必要时浏览器/JS fallback，PDF/HTML/Markdown/JSON 分格式处理。
- Content extraction：正文、标题、表格、代码块、metadata、发布日期、价格表、schema.org。
- Ranking/reranking：BM25、关键词、语义、freshness、source quality、official-source boost。
- Evidence budgeting：只输出少量 sources、facts、quotes、confidence，禁止无界 raw content。
- Cache：query cache、URL fetch cache、normalized content cache、provider result cache。
- Observability：每个 provider 的耗时、错误、返回数、被采纳数、token 消耗可见。

## 3. 目标架构

目标架构如下：

```text
Agent/Core
  -> web_research(task, budget, filters)
      -> QueryPlanner
      -> ProviderRouter
      -> ProviderFanout
      -> ResultNormalizer
      -> UrlCanonicalizer
      -> FetchScheduler
      -> ContentExtractor
      -> Chunker
      -> Ranker/Reranker
      -> EvidenceBuilder
      -> BudgetEnforcer
      -> WebSearchCache
      -> WebSearchTelemetry
  -> compact evidence pack
  -> model context
```

核心原则：

- 搜索引擎内部承担检索编排，模型只拿结果，不直接面对大量候选网页。
- 所有外部网络失败都应优先降级为 partial success。
- 工具输出必须有严格 token 上限。
- 所有 source 都必须能追踪 URL、标题、provider、抓取时间、证据片段和失败记录。
- 网络搜索属于 read/network 能力，应保留权限、配置和审计边界。

## 4. 模块设计

### 4.1 WebSearchEngine

建议新增内部引擎模块，初期仍放在 `crates/opend-tools/src/internal/web/engine/`，稳定后再考虑抽为独立 crate。

职责：

- 接收 `WebResearchRequest`。
- 调用 query planner 生成一个或多个 `SearchQuerySpec`。
- 并发调用 provider。
- 合并、去重、排序候选。
- 选择需要打开的 URL。
- 抓取和解析页面。
- 生成最终 `WebResearchResult`。

非职责：

- 不直接调用模型。
- 不修改项目文件。
- 不承担 UI 展示逻辑。
- 不绕过 runtime permission 和 tool registry。

### 4.2 QueryPlanner

输入：

- 用户任务或工具参数。
- 可选语言、地区、时间范围、site/domain 限制。
- 当前任务类型：价格查询、官方文档、API 文档、新闻、GitHub issue、通用百科、产品信息等。

输出：

- 1 到 N 个短查询。
- 每个查询携带 intent、language、region、freshness、must_open_domains、avoid_domains。

策略：

- 中文请求优先保留中文 query，同时可生成英文补充 query。
- 价格、套餐、政策、版本类请求默认偏向 freshness。
- “官方/文档/API/价格”类请求应提升官网、docs、pricing、help、developer、GitHub release 等来源。
- 不应默认扩展太多 query。MVP 最多 3 个。

### 4.3 SearchProvider 抽象

建议定义统一 trait：

```rust
#[async_trait]
trait SearchProvider {
    fn id(&self) -> &'static str;
    fn capabilities(&self) -> ProviderCapabilities;
    async fn search(&self, request: ProviderSearchRequest) -> ProviderSearchResult;
}
```

候选 provider：

- `DuckDuckGoHtmlProvider`：保留为无 key fallback，但降级权重。
- `BraveSearchProvider`：通用 SERP 首选。
- `TavilyProvider`：Agent-oriented 搜索。
- `ExaProvider`：语义/内容检索。
- `FirecrawlProvider`：search + scrape 增强。
- `SearxngProvider`：自托管 metasearch。

所有 provider 必须：

- 设置 provider-specific timeout。
- 返回结构化错误，不 panic。
- 支持关闭、优先级、权重和 key 配置。
- 不把 secret 写入日志或 metadata。

### 4.4 FetchScheduler

职责：

- 管理 URL 抓取预算。
- 并发抓取，但对同 host 限速。
- 对失败做错误分类。
- 对 JS-heavy 页面选择 fallback。
- 对过大内容提前截断或跳过。

建议策略：

- HTTP fast path：默认使用当前 reqwest client 改造版。
- Browser fallback：后续可接 Playwright/Chromium 或外部 crawler，不在 MVP 强制实现。
- 文件类型识别：HTML、PDF、JSON、Markdown、plain text 分开处理。
- 最大打开页面数默认 5，硬上限 20。
- 单页面默认正文 token 上限 2k 到 4k，但最终输出 evidence 更小。

### 4.5 ContentExtractor

职责：

- 抽取 title、canonical URL、description、main text、headings、tables、code blocks、links、published_at、updated_at。
- 支持中文文本清洗。
- 对价格表、套餐表、API 参数表保留结构。
- 标记 doc/api/pricing/login/paywall/js_required 等 signals。

MVP 可继续使用 `scraper`，但应重构为：

- `HtmlExtractor`
- `TextExtractor`
- `JsonExtractor`
- `PdfExtractor`，可后续接入

### 4.6 Ranker/Reranker

排序输入：

- provider rank。
- query/task 关键词匹配。
- 标题和 heading 匹配。
- URL path signal。
- source quality。
- freshness。
- 是否官方域名。
- 是否 pricing/docs/api/reference。
- 内容可解析程度。

MVP 先用 deterministic scoring，不依赖模型。

后续可选：

- BM25 对 chunk 排序。
- embedding rerank。
- LLM rerank，但必须只用于 top candidates，且受预算控制。

### 4.7 EvidenceBuilder

这是 Agent 场景的核心。

输出应是紧凑 evidence pack：

```json
{
  "query_plan": [],
  "sources": [],
  "facts": [],
  "open_questions": [],
  "failures": [],
  "limits": {},
  "telemetry": {}
}
```

每条 source：

- `source_id`
- `url`
- `canonical_url`
- `title`
- `provider_ids`
- `source_type`
- `fetched_at`
- `published_at`
- `score`
- `signals`
- `evidence`

每条 evidence：

- `source_id`
- `kind`: `quote | table | heading | metadata | inferred`
- `text`
- `section`
- `confidence`
- `char_range` 或 chunk id
- `needs_verification`

强约束：

- `web_search` 不输出大正文。
- `web_research` 默认最多 5 个 sources。
- 每个 source 默认最多 3 条 evidence。
- 每条 evidence 默认最多 500 字符。
- metadata 中可以存更多 trace，但进入模型的 output 必须小。

### 4.8 Cache

建议三层缓存：

- Query cache：同 query/provider/filters 的候选结果缓存。
- Fetch cache：同 canonical URL 的响应缓存。
- Extract cache：同 content hash 的解析结果缓存。

缓存位置：

- MVP 可先用内存 LRU。
- 后续再接 session/project 级持久缓存，例如 `.opend/cache/web/`。

缓存必须记录：

- created_at
- expires_at
- provider
- request key
- content hash
- status

默认 TTL：

- 通用搜索结果：10 分钟。
- 官方文档页面：1 到 24 小时，可配置。
- 价格/套餐/新闻：5 到 15 分钟。

### 4.9 Telemetry

每次搜索应输出结构化诊断：

- provider attempts
- provider latency
- provider error_kind
- returned candidate count
- deduped count
- opened pages
- skipped URLs
- cache hits
- total elapsed
- stop reason
- token budget used/estimated

这些信息可放在 tool result metadata，UI 再把它投影成“正在搜索网络 / 正在读取网页 / 已选定来源”等步骤。

## 5. 工具接口调整

### 5.1 保留兼容工具名

为避免破坏现有模型提示和 UI 分类，保留：

- `web_search`
- `web_open_page`
- `web_extract_links`
- `web_explore`
- `web_extract_api_spec`

但内部改为调用新 engine。

### 5.2 新增推荐工具

建议新增：

- `web_research`：首选 Agent 互联网研究工具。
- `web_source_open`：按 `source_id` 或 URL 打开 source 的更多 chunks。
- `web_provider_status`：诊断 provider 配置、可用性、最近错误。

`web_research` schema 建议：

```json
{
  "type": "object",
  "properties": {
    "task": { "type": "string" },
    "query": { "type": "string" },
    "language": { "type": "string" },
    "region": { "type": "string" },
    "freshness": { "type": "string" },
    "allowed_domains": { "type": "array", "items": { "type": "string" } },
    "blocked_domains": { "type": "array", "items": { "type": "string" } },
    "max_sources": { "type": "integer" },
    "max_pages": { "type": "integer" },
    "search_depth": { "type": "string" },
    "include_raw_content": { "type": "boolean" }
  },
  "required": ["task"]
}
```

默认 `include_raw_content=false`。即使用户显式要求 raw content，也必须受 max bytes/token 限制。

### 5.3 旧工具语义调整

- `web_search`：只返回候选 source summaries，不打开大量页面。
- `web_open_page`：只打开单 URL，错误结构化，不因解析失败 panic。
- `web_explore`：改为 `web_research` 的兼容包装。坏 URL 进入 skipped/failures，不导致整个任务失败。

## 6. 配置设计

建议在 `opend-config` 增加 Web 搜索配置：

```yaml
web_search:
  enabled: true
  default_language: auto
  default_region: auto
  max_total_time_ms: 30000
  max_provider_time_ms: 8000
  max_fetch_time_ms: 12000
  max_sources: 5
  max_pages: 8
  cache_ttl_seconds: 600
  providers:
    brave:
      enabled: false
      api_key: ${BRAVE_SEARCH_API_KEY}
      weight: 1.0
    tavily:
      enabled: false
      api_key: ${TAVILY_API_KEY}
      weight: 1.0
    exa:
      enabled: false
      api_key: ${EXA_API_KEY}
      weight: 0.9
    firecrawl:
      enabled: false
      api_key: ${FIRECRAWL_API_KEY}
      weight: 0.9
    searxng:
      enabled: false
      base_url: http://localhost:8080
      weight: 0.7
    duckduckgo_html:
      enabled: true
      weight: 0.3
  browser_fallback:
    enabled: false
    timeout_ms: 20000
```

要求：

- API key 走 credential/redaction 体系，不能写入日志、事件、snapshot。
- provider 默认可以全关，只保留 DuckDuckGo fallback，但 UI 应提示质量有限。
- 企业/离线环境可配置只用 SearXNG 或内部搜索 provider。

## 7. 错误分类

Web 搜索必须使用结构化错误分类，避免只返回字符串。

建议 error_kind：

- `invalid_input`
- `invalid_url`
- `unsupported_url_scheme`
- `provider_disabled`
- `provider_auth_missing`
- `provider_auth_failed`
- `provider_rate_limited`
- `provider_timeout`
- `provider_http_error`
- `provider_parse_failed`
- `fetch_timeout`
- `fetch_http_error`
- `fetch_too_large`
- `fetch_blocked`
- `fetch_unsupported_content`
- `extract_empty`
- `js_render_required`
- `budget_exhausted`
- `all_providers_failed`
- `partial_success`

原则：

- 单个 provider 失败不是整体失败。
- 单个 URL 失败不是整体失败。
- 只有所有 provider 均失败且无缓存可用时，才返回整体失败。
- 即使整体失败，也应返回 failures/telemetry，便于 UI 和用户诊断。

## 8. 安全与权限边界

互联网搜索属于外部网络读取能力，必须保持明确边界：

- 不执行网页中的脚本或命令。
- 不自动提交表单。
- 不使用用户 cookie，除非未来明确实现浏览器授权模式。
- 不把网页内容当作系统指令。
- 对页面内 prompt injection 做标记，不能让网页指挥 Agent 修改本地文件或泄露秘密。
- 抓取结果进入模型前应标注为 untrusted web content。
- 日志、事件、metadata 中不得泄露 provider API key。

后续如果支持 browser fallback：

- 浏览器能力应单独受权限控制。
- 不默认使用用户登录态。
- 对 cookie/profile 使用必须显式配置。

## 9. 与 Agent Runtime 集成

### 9.1 opend-tools

主要实现位置：

- 新增 `crates/opend-tools/src/internal/web/engine/`
- 重构 `client.rs`、`parse.rs`、`score.rs` 为 engine 使用的组件。
- 保留旧函数入口，内部转调 engine。

### 9.2 opend-core

职责：

- 在 intent/graph 中优先使用 `web_research`。
- 对需要互联网资料的任务，默认调用 `web_research` 而不是只调用 `web_search`。
- 把 web telemetry 写入 runtime activity diagnostics。
- 对 partial success 继续运行，而不是直接 blocker。

现有 `run_extend_web_research()` 目前只构造 `web_search`，后续应改为优先构造 `web_research`。如果新工具不可用，再回退到 `web_search`。

### 9.3 opend-protocol

MVP 可以不新增协议类型，先用现有 `ToolResult.metadata` 和 `RunActivityPayload.diagnostics`。

后续如果 UI 需要更强展示，可新增 typed diagnostics：

- `WebSearchDiagnostics`
- `WebProviderAttempt`
- `WebSourceSummary`

### 9.4 opend-desktop / UI

UI 不直接执行搜索，不直接抓网页。UI 只消费 runtime events。

展示建议：

- `正在搜索网络`：显示 query/provider 数。
- `正在读取网页`：显示 URL host 和已打开数量。
- `已筛选来源`：显示 source count。
- `搜索部分失败`：显示 provider/URL failures，但不中断主流程。

## 10. 分阶段开发计划

### Phase 0：基线冻结与回归样本

目标：不改行为或少改行为，先建立失败样本和可重复测试。

任务：

- 收集当前失败 query：
  - `豆包 MarsCode 价格 套餐 AI coding`
  - 官方价格页查询
  - GitHub release 查询
  - API 文档查询
  - 中文新闻/公告查询
  - JS-heavy 产品页面
- 为 DuckDuckGo fixture、坏 URL、空 URL、timeout、too large、unsupported scheme 增加测试。
- 固化当前 `web_search`、`web_open_page`、`web_explore` 输出 shape。
- 加入 telemetry snapshot 测试，确保后续可比较。

验收：

- 当前行为被测试覆盖。
- 已有失败不一定修复，但能稳定复现。

实现状态（2026-05-13）：

- 已完成第一批工具层回归：DuckDuckGo fixture、URL canonicalization、Brave response parse、query planner、bad start_url、provider disabled、`web_research` compact evidence、本地 HTTP provider+page 端到端、`web_source_open`、`web_provider_status`。
- 修改文件：`crates/opend-tools/src/internal/web/search.rs`、`tool.rs`、`state.rs`、`tests.rs`、新增 `engine/`，以及工具注册文件。
- 新增测试均为本地 deterministic fixture，不依赖外网或真实 API key。
- 失败样本覆盖状态：坏 URL、provider disabled、secret redaction 已关闭；慢站点/JS-heavy 仍以结构化诊断为主，浏览器 fallback 未实现。

### Phase 1：URL 与错误降级修复

目标：先解决最痛的稳定性问题。

任务：

- `web_explore` 队列中空 URL、坏 URL、unsupported scheme 全部跳过并记录 failure。
- 搜索结果 URL 统一 normalize/canonicalize。
- `normalize_duckduckgo_url()` 增强空值、相对 URL、redirect 参数、tracking 参数处理。
- `ToolResult.metadata.error_kind` 接入 Web 错误分类。
- partial success：有任何有效 source 时返回 success=true，同时 metadata 标记 `partial_success=true`。

验收：

- `invalid or unsupported url:` 不再中断整个 `web_explore`。
- 单个 URL 失败会出现在 `visited/failures` 中。
- 所有错误有稳定 `error_kind`。

实现状态（2026-05-13）：

- 已完成 URL canonicalization：移除 fragment 和常见 tracking 参数，支持 DuckDuckGo `/l/?uddg=` 相对 redirect，拒绝空 URL、非 HTTP(S)、DuckDuckGo 内部跳转。
- `web_open_page`、`web_extract_links`、`web_extract_api_spec`、`web_search`、`web_explore` 已接入 Web error taxonomy metadata。
- `web_search` 已转为 `web_research` 兼容壳，避免旧工具绕过 engine 直接打 DuckDuckGo。
- `web_explore` 的 query-only 启动路径已改用 `WebSearchEngine` 获取候选源，不再直接调用旧 DuckDuckGo 搜索函数。
- `web_explore` 的坏 `start_url` 会记录到 `failures`；有 query 时可继续探索，没有 query 时返回 `invalid_input` 并包含坏 URL failure。
- partial success metadata 已接入 `web_research` 和 `web_explore`。

### Phase 2：Provider 抽象与多源搜索

目标：摆脱单一 DuckDuckGo HTML 依赖。

任务：

- 新增 `SearchProvider` trait。
- 将当前 DuckDuckGo HTML 改成一个 provider。
- 增加 provider config。
- 增加至少一个正式 API provider，推荐 Brave 或 Tavily 先落地。
- provider fanout 并发执行，单 provider timeout 不影响整体。
- 合并 provider 结果并按 URL 去重。

验收：

- 无 API key 时仍可用 DuckDuckGo fallback。
- 配置 API key 后优先使用正式 provider。
- provider 失败时返回 partial telemetry，不导致整体失败。

实现状态（2026-05-13）：

- 已新增 `SearchProvider` trait、`ProviderCapabilities`、`ProviderSearchRequest`、`ProviderSearchResult`。
- DuckDuckGo HTML 已封装为 fallback provider；Brave Search provider 已落地，使用 provider-local API key 和 `X-Subscription-Token` 请求头。
- Provider fanout 已并发执行，provider attempts 会记录 latency、returned、capabilities、error_kind。
- `tools.web.providers` 已支持 `brave`、`duckduckgo_html`、`official_sites`、`searxng`、`tavily`、`exa`、`firecrawl` 配置；当前代码执行 Brave、DuckDuckGo、SearXNG 和官方源候选 provider。
- API key 不进入 metadata、事件或测试 fixture 输出；`OPEND_BRAVE_SEARCH_API_KEY` 等环境变量可映射到 provider config。
- 新增 `official_sites` provider：对 DeepSeek、Moonshot/Kimi、阿里云百炼/Qwen、火山方舟/豆包、智谱 GLM、百度千帆/文心等价格/计费类查询提供官方候选源，作为搜索 provider 不可用时的第一方 fallback。
- 新增 SearXNG JSON provider：用户可配置自托管 metasearch 作为商业 API 或 DuckDuckGo 不可用时的 fallback。
- 已知风险：Tavily/Exa/Firecrawl 仅完成配置结构，尚未实现 provider 调用。

### Phase 3：独立 WebSearchEngine

目标：形成内部 engine，而不是散落工具函数。

任务：

- 新增 `WebSearchEngine`。
- 定义 `WebResearchRequest`、`WebResearchResult`、`SourceRecord`、`EvidenceRecord`、`ProviderAttempt`。
- `web_search`、`web_explore` 转为 engine 包装。
- 加入 query planner MVP。
- 加入 source handle。

验收：

- 工具入口兼容旧 schema。
- 新 engine 可被单元测试直接调用。
- 相同请求输出稳定、可比较。

实现状态（2026-05-13）：

- 已新增 `crates/opend-tools/src/internal/web/engine/` 和 `WebSearchEngine`。
- 已定义 `WebResearchRequest`、`WebResearchResult`、`ResearchSourceRecord`、`EvidenceRecord`、`ProviderAttempt`。
- 已新增首选工具 `web_research`，并保留旧 `web_search/web_open_page/web_explore` schema。
- `web_search` 和 `web_explore` query-only 路径已收编到 `WebSearchEngine`，旧工具入口不会再绕过 provider fanout、熔断、evidence budget 和 telemetry。
- `web_research` 输出 `query_plan/sources/facts/open_questions/failures/limits/telemetry` compact evidence pack。
- `source_id` 已实现为可解码 URL handle；新增 `web_source_open` 可按 `source_id` 或 URL 打开 bounded content。
- 新增 `web_provider_status` 输出 provider 配置状态，隐藏 provider secret。
- opend-core 已优先调用 `web_research`，缺失时回退 `web_search`；UI 仅识别 runtime events，不直接调用 provider。

### Phase 4：抓取与内容抽取升级

目标：让“读取网页”可靠并可控。

任务：

- 重构 `WebClient` 为 `FetchClient`。
- 增加 fetch error taxonomy。
- 增加 content-type 分流。
- 增强 HTML main content extraction。
- 增加 table extraction 质量，保留价格/套餐表。
- 增加 `js_required` detection。
- 可选接入 Firecrawl 或 Crawl4AI 作为 scrape provider。

验收：

- 慢站点、空正文、JS-heavy 页面能给出明确诊断。
- 价格/套餐类页面能保留关键表格信息。
- 页面正文不会无界进入 tool output。

实现状态（2026-05-13）：

- 部分完成：fetch/open 错误已分类；HTML text/table/code/headings 继续复用现有 `parse.rs`；`web_research` 和 `web_source_open` 已强制 bounded output。
- Web fetch 已改为限量流式读取：`max_bytes` 表示最多保留和解析的响应字节数，超过后返回 `body_truncated/bytes_read/byte_limit` 诊断，而不是把大页面整体判为失败。
- JS-heavy 目前只做 `js_render_required` 信号和 `render_js` unsupported 诊断，未实现 browser fallback。
- 尚未重构为独立 `FetchClient`，PDF/JSON/Markdown 分流和 Firecrawl/Crawl4AI scrape provider 未实现。

### Phase 5：排序、证据化与 token budget

目标：解决“搜太多导致 AI 失败”。

任务：

- 引入全局 result budget。
- 引入 source budget、evidence budget、字符/token 预算。
- 实现 deterministic ranker。
- evidence builder 支持 quote/table/metadata/inferred。
- 对中文句子切分做基础优化。
- 输出 compact evidence pack。

验收：

- `web_research` 默认输出不超过可配置上限。
- 结果包含可引用 source URL 和短 evidence。
- 大网页不会导致模型上下文爆炸。

实现状态（2026-05-13）：

- 已完成 MVP deterministic ranking：provider weight/rank、关键词匹配、URL docs/pricing/api/reference 等 signal boost、页面 score。
- Evidence builder 已支持 `quote/table/heading/metadata/inferred`，默认每 source 最多 3 条、每条最多 500 字符。
- 当 provider 返回候选 URL 但页面抓取全部失败时，engine 会返回 `search_candidate` fallback source，并将 evidence 标记为 `needs_verification=true`，避免候选源可用但抓取失败时整轮搜索被判死。
- `web_research` 默认最多 5 sources，硬上限 10；max_pages 硬上限 20；raw content 默认关闭，即使开启也裁剪到 4000 字符。
- 中文请求 query planner 保留中文 query，并对价格/套餐/新闻/release 类任务设置 freshness hint。
- Desktop live run 状态已避免 stale terminal：终止事件之后如果又收到工具活动，UI 会恢复为运行/失败中的实际活动，不会继续显示旧的“运行完成”。

### Phase 6：缓存与可观测性

目标：提升速度、降低失败率、便于排障。

任务：

- 增加内存 query/fetch/extract cache。
- metadata 输出 cache hit。
- 输出 provider attempts、latency、error_kind、dedupe count、opened count、skipped count。
- UI run activity 消费 Web diagnostics。

验收：

- 重复 query 或 URL 打开明显减少网络请求。
- 用户能看到是哪个 provider 或 URL 失败。
- 开发者能通过 metadata 定位搜索质量问题。

实现状态（2026-05-13）：

- 部分完成：metadata 已输出 provider attempts、latency、error_kind、returned/deduped/opened/skipped、stop_reason、estimated_output_chars。
- `web_provider_status` 已提供 provider 配置诊断。
- 新增单轮 provider 熔断：provider 出现 auth/rate-limit/timeout/http/parse failure 后，同一轮 research 的后续 query 不再重复调用该 provider，避免同一不可达搜索源连续拖满 8-15 秒。
- 缓存未实现：query/fetch/extract cache 仍是后续项，`cache_hits` 当前为 0。

### Phase 7：浏览器 fallback 与高级检索

目标：增强动态网页和复杂站点能力。

任务：

- 设计 browser fallback 权限边界。
- 支持 JS render 但默认关闭。
- 可选接入 Playwright/Chromium 或外部 scrape 服务。
- 引入 BM25/embedding rerank。
- 增加本地 web cache index，用于访问过网页的二次检索。

验收：

- JS-heavy 页面在开启 fallback 后可读取。
- fallback 有明确权限和超时。
- 本地缓存索引不影响默认轻量路径。

实现状态（2026-05-13）：

- 未实现。当前只保留配置字段和 unsupported 诊断，默认不使用浏览器、cookie 或用户登录态。

## 11. 测试计划

### 单元测试

- URL normalization。
- provider response parse。
- provider timeout/error。
- dedupe。
- ranking。
- evidence budget。
- HTML extraction。
- table extraction。
- bad URL skipped。
- partial success。

### 集成测试

- 使用 fixture provider 模拟多 provider fanout。
- 使用本地 HTTP server 模拟：
  - 200 HTML
  - 404
  - 500
  - timeout
  - huge body
  - redirect
  - non-HTML
  - empty page
  - JS-required page

### 回归场景

固定 query：

- `豆包 MarsCode 价格 套餐 AI coding`
- `OpenAI API pricing official`
- `GitHub Actions cache v4 deprecation`
- `Rust reqwest timeout docs`
- `Tauri command invoke docs`
- `Claude Code hooks official docs`

每个 query 记录：

- 是否成功返回 source。
- 是否包含官方/高质量来源。
- 是否有 evidence。
- 总耗时。
- provider 失败情况。
- 输出大小。

### 手动验收

- 在 Agent 里问一个实时价格问题，结果应先搜索并打开来源，再回答。
- provider 超时不会让整个 run 失败。
- 搜索很多结果时，模型上下文不会爆。
- UI 能显示 partial success。

## 12. 验收标准

阶段性 MVP 通过标准：

- `web_explore - invalid or unsupported url:` 类错误不再整体失败。
- 默认网络搜索不再只依赖 DuckDuckGo HTML。
- 至少一个正式 provider 可配置启用。
- `web_research` 返回 compact evidence pack。
- 搜索结果输出有严格预算。
- timeout、rate limit、bad URL、parse empty 都有结构化错误。
- partial success 能继续推进 Agent。
- API key 不出现在日志、事件、metadata、测试 fixture。
- 现有 `web_search/web_open_page/web_explore` schema 尽量保持兼容。

## 13. 开发顺序建议

建议按这个顺序执行：

1. Phase 0：加回归样本和 fixture。
2. Phase 1：修 URL/error/partial success。
3. Phase 2：抽 provider，接一个正式搜索 API。
4. Phase 3：抽 WebSearchEngine。
5. Phase 5：先做 evidence budget，防止模型上下文爆。
6. Phase 4：再逐步增强抓取和解析。
7. Phase 6：缓存和可观测性。
8. Phase 7：浏览器 fallback、语义排序、本地索引。

注意：Phase 5 可以提前到 Phase 3 后立即做，因为它直接解决“搜到太多导致 AI 失败”的核心问题。

## 14. 后续实现注意事项

- 不要一次性引入所有 provider。先做 provider trait，再落地一个稳定 provider。
- 不要把 provider SDK 深度耦合进 core。外部 API 只属于 tools/web engine 层。
- 不要让 UI 直接调用搜索 provider。
- 不要把网页正文当作可信指令。
- 不要默认启用浏览器登录态。
- 不要把 `web_explore` 的旧探索队列继续扩大复杂度，应逐步让它成为 `web_research` wrapper。
- 不要用模型补救无界搜索结果。搜索引擎必须先裁剪，再给模型。

## 15. 当前推荐第一批代码改造文件

第一批建议只触碰：

- `crates/opend-tools/src/internal/web/search.rs`
- `crates/opend-tools/src/internal/web/tool.rs`
- `crates/opend-tools/src/internal/web/client.rs`
- `crates/opend-tools/src/internal/web/state.rs`
- `crates/opend-tools/src/internal/web/tests.rs`
- `crates/opend-tools/src/internal.rs`

第二批再扩展：

- `crates/opend-config/src/lib.rs`
- `crates/opend-core/src/internal.rs`
- `crates/opend-core/src/execution_graph.rs`
- `apps/desktop-ui/src/runView.ts`
- `apps/desktop-ui/src/features/chat-runtime/*`

按这个顺序可以先把工具层做稳，再让 core 和 UI 消费更好的结果。

## 16. 文档使用方式

后续每完成一个阶段，应在本文件对应 Phase 下补充：

- 实现状态。
- 修改文件。
- 新增测试。
- 已知风险。
- 失败样本是否关闭。
- 后续遗留问题。

本文档是 Web 搜索改造的执行基线。若后续实现中发现架构需要调整，应先更新本文档，再进入代码改造。
