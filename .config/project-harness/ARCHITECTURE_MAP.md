# 4C 领域模块地图与工程护栏（Architecture Map & Project Harness）

本文件为所有 AI Coding Agent（Claude Code / Codex / Antigravity 等）提供单页仓库拓扑索引与反腐化边界。
**修改或新增任何文件前，必须先核对本地图，优先复用或拆解既有模块，严禁无脑新建散装文件或往巨石文件继续堆叠代码。**

---

## 1. 硬性棘轮门禁（由 `scripts/check_project_harness.py` 自动强制执行）

1. **单文件生产代码行数上限**：
   - 前端非测试源码（`web/src/**/*.{ts,tsx,css}`）：新文件 **`≤ 500 行`**。
   - Rust 非测试源码（`crates/**/*.rs`，不含底部顶层 `#[cfg(test)] mod ...` 内联测试块）：新文件 **`≤ 700 行`**。
   - 历史存量超标文件锁死在 `.config/project-harness/baseline.json` 的 `legacy_file_line_ceilings` 中，实行 **只减不增棘轮（Ratchet）**：任何改动不得让存量超标文件净增哪怕 1 行；文件瘦身后可运行 `python3 scripts/check_project_harness.py --tighten-baseline` 单向收紧水位线。
2. **高密度目录顶层平铺预算**：
   - `crates/cccc-daemon/src/ops`、`web/src/pages/chat`、`web/src/components`、`web/src/components/modals`、`web/src/components/messageBubble` 的顶层直接非测试源码文件数受 `directory_direct_file_ceilings` 严格封顶。新增能力优先并入既有领域子目录，禁止在顶层继续平铺散装 helper。
3. **跨层单向依赖锁**：
   - **Rust Workspace**（`scripts/check_crate_boundaries.py`）：`cccc-contracts` 不得依赖 `cccc-cli / cccc-web / cccc-mcp / cccc-daemon`；`cccc-core` 不得依赖 `cccc-cli / cccc-web`。
   - **Web UI 层**：`web/src/components/ui/**` 为纯无状态原子组件层，严禁反向 import `stores/`、`features/`、`pages/` 或 `services/`。

---

## 2. 后端与多端客户端拓扑（`crates/` & `apps/`）

| 路径 | 唯一职责边界 |
| :--- | :--- |
| `crates/cccc-contracts` | 跨进程 / 跨端线级数据结构与协议契约（NeedsYou、Actor、Event、IPC 请求响应），零重型运行时依赖 |
| `crates/cccc-core` | 本地账本存储（Append-only Ledger）、GroupDoc、HomeLayout、系统提示词、共享群状态机与 Chet 历史核心 |
| `crates/cccc-runtime` | 进程树托管、PTY 终端会话、子进程生命周期守卫 |
| `crates/cccc-daemon` | 核心后台守护进程（`ops/` 业务动作、`session_owner/` 结构化与 ACP 会话编排、跨机共享同步与通知推送） |
| `crates/cccc-mcp` | 暴露给受管 Agent 的 MCP 工具集定义与路由（`cccc_bootstrap`、`cccc_message_*`、`cccc_agent_state` 等） |
| `crates/cccc-web` | Axum HTTP / SSE / WebSocket 服务与静态前端资源托管 |
| `crates/cccc-cli` | `cccc` 命令行入口、TUI 界面、自更新与局域网工作区宿主工具 |
| `crates/cccc-client-core` | 桌面壳与移动伴侣端共用的 Rust 客户端内核（Ed25519 免明文配对签名、SQLite 离线幂等队列、UniFFI 绑定） |
| `apps/mac-tauri` | macOS Tauri 2 原生桌面薄壳：**100% 零复制内嵌 `web/dist`**，仅负责菜单栏、全局快捷键、系统通知与 sidecar 托管，绝不在此复制前端业务 UI |
| `apps/ios` & `apps/android` | SwiftUI / Jetpack Compose 原生轻量伴侣端：严格恪守 Companion 边界（仅承载跨主机 `Needs You` 审批/回复/扫码配对/小组件/推送，不跑本地 daemon） |

---

## 3. 前端模块地图与关键隐藏入口索引（`web/src/`）

> **防重造警示**：以下能力在代码库中已有成熟实现（部分通过 `createPortal` 挂载），**动工前务必先检索复用**：

| 领域 / 功能 | 唯一归属模块路径 | 说明与注意事项 |
| :--- | :--- | :--- |
| **共享工作组成员栏 & 顶栏邀请入口** | `web/src/pages/chat/ChatMembers.tsx` | 通过 `createPortal` 将按钮挂载至聊天顶栏 `sidePanelControlsHost`：本地未共享群向管理员透出 `UserPlus` 一键邀请；已共享群展开右侧 `w-60` 常驻成员与智能体树分栏 |
| **邀请入群 & 跨组桥接弹窗** | `web/src/features/connect/GroupConnectionsControl.tsx`、`GroupConnectionsPanel.tsx`、`web/src/features/sharedGroups/*` | 统一由 `useModalStore.getState().setGroupConnections(groupId)` 唤起；默认主流程为「邀请入群」（`SharedGroupPanel`），次级 Tab 为跨组桥接 |
| **实时流式回合 & 步骤节奏条** | `web/src/pages/chat/InlineLiveTurn.tsx`、`inlineLiveTurnModel.ts`、`web/src/components/messageBubble/WorkRhythmBar.tsx`、`workRhythmModel.ts`、`streamSanitizers.ts` | 实时流与落盘气泡共享 `turnDisclosureStore` 与左基准线几何；流式静默标记 `[NO_REPLY]` 与命令环境前缀在 `streamSanitizers.ts` 统一净化 |
| **消息虚拟列表 & 耗时分组** | `web/src/components/VirtualMessageList.tsx`、`web/src/components/virtualMessageList/grouping.ts`、`MessageBubble.tsx` | 账本真实响应耗时 `computeMessageTurnDurations` 在 `grouping.ts` 计算；视觉微距在 `web/src/styles/previewMessage.css` |
| **底部输入舱 & 目标路由** | `web/src/pages/chat/ChatComposer.tsx`、`useComposerStore.ts` | 承载 `@` 提及、排队发送、附件与单目标引擎快捷切换胶囊 |
| **Chet 全局跨群助理 & 语音** | `web/src/features/chet/*`、`web/src/features/codexVoice/*` | 矢量动态形象位于 `ChetHead.tsx`（顶层静止底座 + `<g data-frame="...">` 6 帧表情契约，见 `previewShell.css`） |
| **现代主题 Token 与样式测试契约** | `web/src/styles/previewTheme.css`、`previewShell.css`、`previewMessage.css` | **铁律**：`workspaceDiff.contrast.test.ts` 会扫描 `previewTheme.css` 中**第一个** `:root[data-ui-style="preview"].dark {` 与 `:not(.dark) {` 块读取 `--color-bg-primary` 等核心变量，新增主题变量必须直接合入原有主 token 块，严禁在文件头部前置同名选择器块 |
| **多语言字典对称契约** | `web/src/i18n/locales/{zh,en,ja}/*.json` | 任何新增或删除文案 key 必须三语同步，并跑通 `src/i18n/localesParity.test.ts` |
