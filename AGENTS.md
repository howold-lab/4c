按已有接口和调用者使用的行为完成任务。

## 工程护栏（Project Harness — 防膨胀与防乱写铁律）

任何 AI Agent 在本仓库编码前，必须先阅读 [`.config/project-harness/ARCHITECTURE_MAP.md`](.config/project-harness/ARCHITECTURE_MAP.md) 了解模块唯一归属与隐藏组件索引（如 `createPortal` 顶栏入口、主题 CSS 扫描契约等）：

1. **先查复用，严禁盲目新建或堆砌巨石**：
   - 新增文件前必须先检索现有 `features/`、`components/` 与 `crates/`，确认无法复用既有模块后再创建；
   - 严禁往历史大文件（如 `ChatTab.tsx`、`VoiceSecretaryComposerControl.tsx`、`actor_delivery_worker.rs` 等）继续堆叠逻辑——修改存量超标文件时必须顺手拆解减重。
2. **硬性棘轮门禁（Pre-commit 与 CI 自动拦截）**：
   - 单文件生产代码上限：前端新文件 `≤ 500 行`，Rust 新文件 `≤ 700 行`；存量超标文件受 `.config/project-harness/baseline.json` **只减不增棘轮**锁死；
   - 高密度平铺目录（`crates/cccc-daemon/src/ops`、`web/src/pages/chat` 等）受顶层直接文件数预算封顶；
   - 跨层边界：`web/src/components/ui/**` 严禁反向引用 `stores / features / pages / services`，Rust crate 边界由 `scripts/check_crate_boundaries.py` 强制校验；
   - 提交前必须确保 `python3 scripts/check_project_harness.py` 与 `scripts/quality_gate.sh fast` 全绿通过。
3. **跨会话可恢复性**：
   - 关键约束、基线与验收测试必须固化在仓库代码、测试与工作组状态（`cccc_agent_state` / `cccc_task`）中，不依赖易失的聊天上下文猜测。

## UI 验收标准

UI 不好看、动画不优美、体验不自然，都按 Bug 处理。功能可用只是基本要求。产品判断和审美取舍由人主导，AI 负责实现和验证。

- **视觉**　全产品沿用统一的设计语言。用留白、对齐和层级组织信息，允许高密度，避免拥挤、过度卡片化和容器嵌套。颜色、阴影和渐变要有明确用途。去掉装饰性小字和无意义的说明。功能页不随意加口号。
- **交互**　把复杂度留在底层。优先展示主要操作，次要功能按需展开。操作后立即给出反馈，后台处理尽量不打扰用户。日常操作保持克制，关键时刻可以有仪式感。
- **动效**　进入和退出都要有清楚的来处和去向。检查打开、关闭、取消和返回的完整过程，确保位置、节奏与用户操作连贯。
- **文案**　说人话，一句话只表达一个意思。告诉用户结果和必要操作，省去内部实现、需求文档腔和报告腔。还能删掉三成而不影响理解，就继续删。
- **验证与演示**　优先用真实产品走完交互，检查视觉层级、操作反馈和动效。即使只看一次的新手引导，也值得打磨四五版。

## ui-sdk

Before using ui-sdk, follow the ui-sdk skill if it's installed, and read `web/node_modules/@ui-sdk/react/docs/llms.txt`. To build a new component, also search `web/node_modules/@ui-sdk/react/docs/core.md` by heading, and read `rendering.md` next to it.
