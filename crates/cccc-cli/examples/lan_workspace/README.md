# 局域网共享工作区

macOS、Linux、Windows 共用 `cccc shared workspace`。成员直接用 4C 接收项目、编辑并同步草稿。
群主电脑需要安装支持 SHA-256 仓库的 Git。4C 在自己的数据目录里管理独立的版本库，无需 Git 托管服务。
Windows 群主请用 Git for Windows。建议使用 NTFS，带执行标记的文件需要卷支持备用数据流。
两端需使用相同版本的 4C。选择能被其他成员直接访问的电脑做群主。
文件走独立的局域网 QUIC 端口，不经过中继。端口由后台选择并在重启时复用。

网页端从「邀请入群」选择「开始共享」，准备好后复制邀请。首次共享只导入已提交的项目文件，没有仓库或提交时从空文件夹开始。
成员在「新建/加入 → 加入群聊」粘贴密钥，点击「加入」。4C 会自动下载共享文件夹，并将它设为新工作组的工作目录。旧密钥缺少文件夹地址时，请群主重新复制。
后台自动为新建的本机 Agent 准备独立草稿。保存后自动同步。重启时，原先运行的 Agent 在原工作目录恢复，文件同步在后台独立重连。已有会话、外部会话和手动指定的目录保持原样。
退出、被移出或收到共享结束通知后，本机托管副本和预览会清理。尚未同步的修改保存在 `CCCC_HOME/workspaces/recovered/<共享组 ID>/`。手动下载的文件、原始项目和聊天记录保留。

## 从仓库构建

在仓库根目录按项目要求安装 Rust、Node 和原生编译依赖。两台机器都更新到同一提交后运行以下命令。

```sh
node scripts/prepare_rust_web_assets.mjs --install-deps
cargo build --release --locked -p cccc --bin cccc
```

Windows 从 PowerShell 启动 `.\target\release\cccc.exe web`。使用 Git for Windows 的标准安装目录，命令行也可用 `--git` 指定本地 `git.exe` 的绝对路径。
macOS 和 Linux 从 `./target/release/cccc web` 启动。手动运行群主命令时也可用 `--git` 指定 Git 的绝对路径。

升级前备份 `CCCC_HOME`。旧版 macOS 和 Linux 群主首次打开已有共享时，4C 会调用之前缓存的导出工具，核对主版本、各草稿和文件内容后切换到 Git。旧库保留在原处。缺少导出工具时，恢复原缓存，或在本次启动时用 `CCCC_LAYERFS_BIN` 指向可信的旧版 LayerFS 2.0 可执行文件。转换成功后即可移除该设置。新共享不需要旧工具。

## 通过命令行加入

群主先确认已提交的项目文件适合共享。请将密钥私下交给受邀人。成员无需另开同步进程。

```sh
# 群主
cccc shared share "$GROUP" --name alice
cccc shared invite "$GROUP"

# 成员
cccc shared join --name bob < "$INVITATION_FILE"
```

保存时只上传变动的文件，连续编辑会合并。正在运行的 `watch` 会输出其他分支的
`workspace.updated` 事件，包含分支、版本、最近一次保存的文件数和路径摘要。
两端都支持自动预览时，事件中的 `preview_path` 指向本机只读目录。例如队友修改了
`src/api.ts`，收到事件后可直接读取该目录下的 `src/api.ts`。同一台机器上监听这个工作组的
Agent 共用缓存。预览只包含启用这项功能后保存过、当前不超过 1 MiB 的文件。更大的文件
仍可用 `fetch` 取回。如果文件变大，新预览不会留下旧内容。

一次保存的改动全部校验后才切换目录。断线期间错过多次保存时，重新获取该分支的预览文件。
每个分支保留当前和上一份预览，请从最新事件读取路径。需要完整项目或固定目录来运行测试时，
请取出独立副本并核对版本号。旧服务、公共版本更新及预览不可用时仍会收到变更摘要。
Agent 读取工作组详情或收件箱时可通过 `workspace_updates` 查看最近的变动。监听进程不会向聊天发消息，也不会启动其他 Agent 或改写它的工作目录。

```sh
# 如需检查，GROUP 为本机组 ID，OWNER 为群主共享文件夹的局域网地址和端口。
member() { cccc shared workspace --group "$GROUP" --owner "$OWNER" "$@"; }
member status bob-dev
member list
member fetch main ./latest
member fetch agent-alice-dev ./review-alice
```

`status` 显示本地版本、公共版本、是否有新版、是否有待同步修改，以及各分支最近一次变更。
`fetch` 只写入新目录。发布后已有目录保持原样，核对新版后再整合本地改动。

## 发布与恢复

群主另开终端，使用相同的函数和变量审阅。仅当草稿与主版本都没有变化才发布。

```sh
owner() { cccc shared workspace --group "$GROUP" "$@"; }
base=$(owner fetch main ./published)
draft=$(owner fetch agent-bob-dev ./review)
diff -ru ./published ./review
# 确认改动后单独执行
owner publish agent-bob-dev --at "$draft" --expected "$base"
```

发生冲突时双方草稿都保留。当前不会自动合并或同步删除。移除成员后会阻止后续请求，不能收回已下载的副本。

- 支持 UTF-8 文件名、普通文件、二进制和可执行标记。排除多数隐藏文件、常见构建目录与依赖目录，拒绝链接。导入前请检查内容。
- 不设固定文件数、单文件或项目总容量配额。压缩、解压和版本存储都需要磁盘空间。空间不足时先释放空间再重试。
- 下载复用本组最近的压缩包。同版中断后重试原命令可续传，完整校验通过才解包。若已经入群，使用 `fetch main` 重试。
- 修改大文件会重新传输这个文件。群主暂存分块上传，短时断线可按偏移续传。群主服务重启、暂存过期或文件内容改变后会重新传输。
- 旧的独立入口仍可通过 `cargo build --locked -p cccc --example lan_workspace` 构建，用于隔离验证。
