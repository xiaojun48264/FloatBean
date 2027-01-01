# ADR 0007 逐跳校验更新来源，锁定安装包后复核摘要

已采用 · 2027-01-01 · 实现基线 `7fd8915`

## 背景

浮豆在本地完成截图、识别和翻译。软件更新需要读取 GitHub Releases，还要跟随资源重定向。仅检查初始地址会漏掉后续目标。仅在下载结束时计算摘要，安装前文件仍可能被替换。

## 决策

[产品第 15 章](../FloatBean.md)和[架构第 01 章](../architecture/FloatBean-Architecture.md)限定出站用途。更新器仅通过 HTTPS GET 查询 `xiaojun48264/FloatBean` 的发布信息，获取校验清单和安装包。请求不附带截图、原文、译文、性能样本或设备信息。

[启动检查](../../crates/floatbean/src/update.rs)默认开启，延迟 3 秒，发起请求前重新检查设置和退出状态。离线或没有新版本时静默返回。关闭自动检查后，用户仍可手动检查。检查、下载和安装是独立操作。

### 发布信息和网络请求

| 责任方 | 拒绝条件与处理 |
| --- | --- |
| [fb-core](../../crates/fb-core/src/update.rs) | 按 SemVer 比较版本，排除草稿和预发布版。只接受对应标签下的 `floatbean-<version>-windows-x64-setup.exe` 和 `SHA256SUMS.txt`。核对仓库、标签、单个文件名和下载路径。缺失、重复或摘要冲突时停止。 |
| [fb-win](../../crates/fb-win/src/update.rs) | 使用 `WINHTTP_FLAG_SECURE` 和 `WINHTTP_FLAG_REFRESH`。设置 `WINHTTP_OPTION_REDIRECT_POLICY_NEVER` 失败时终止。手动跟随至多 5 次重定向。每一跳都用 `WinHttpCrackUrl` 复核 HTTPS、443 端口、无用户凭据及允许的主机和路径。 |
| [更新管理器](../../crates/floatbean/src/update.rs) | 限制发布元数据为 2 MiB、摘要文件为 256 KiB。线程创建失败时恢复可操作状态。取消下载后回到可下载状态，失败时清理损坏的缓存。 |

WinHTTP 句柄由发起请求的工作线程独占，按请求、连接、会话的顺序释放。其他线程只设置 `AtomicBool` 取消标记。工作线程在请求和分块读取之间检查标记，阻塞调用由超时限制。这样避开跨线程关闭时的句柄复用竞态，代价是取消可能要等当前调用返回。

### 下载和执行之间的文件所有权

1. 安装包上限为 512 MiB。检查声明的大小和累计写入量。响应提供有效 `Content-Length` 时，还要核对实际字节数。
2. 使用 `create_new` 和 `FILE_FLAG_OPEN_REPARSE_POINT` 新建 `.part` 文件。写完后由 [publish_file](../../crates/fb-win/src/lib.rs) 调用带 `MOVEFILE_WRITE_THROUGH` 的 `MoveFileExW` 发布到缓存目录。新下载及复用缓存均须通过 SHA-256 校验才能进入待安装状态。
3. 启动前，`LockedInstallerFile::open_and_hash` 仅允许 `FILE_SHARE_READ`，拒绝目录和重解析点。通过已打开的句柄重新计算摘要，并用 `GetFinalPathNameByHandleW` 取最终路径。
4. 校验匹配后用 `Command::new` 直接启动。等待[安装器握手](0008-installer-handshake.md)期间保持句柄打开。握手成功后由更新管理器保留 `LaunchedInstallerLock`，直到应用退出。

## 影响与验证

摘要用于核对文件与发布清单是否一致。清单和安装包来自同一个发布渠道，发布者身份还需单独验证签名。调整[发版工作流](../../.github/workflows/release.yml)的文件名时要同步核对更新解析器。

核心测试覆盖越界地址、版本和冲突摘要。平台测试覆盖并发写入、删除与启动前篡改。更新管理器测试覆盖离线启动、延迟期间关停自动检查和损坏缓存。按 [P01](../development/regression-matrix.csv) 复测自动检查开关，关闭且未手动检查时全流程应零出站。
