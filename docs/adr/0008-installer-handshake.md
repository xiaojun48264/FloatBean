# ADR 0008 安装器就绪后主应用才退出

已采用 · 2027-01-01 · 实现基线 `7fd8915`

## 背景

创建安装进程后，用户仍可能拒绝 Windows 用户账户控制（UAC）授权。此时若主进程已退出，未保存的标注和贴图就会丢失。另一种情况是用户很晚才批准授权，安装器可能按 `/FORCECLOSEAPPLICATIONS` 关闭仍在使用的会话。

## 决策

[桌面控制器](../../crates/fb-ui/src/desktop.rs)发现未保存的编辑或贴图时，先显示 Rune 自绘确认框。用户确认只发出 `UpdateAction::Install`，保留当前会话。完成[安装包复核](0007-update-download.md)后，[Windows 启动代码](../../crates/fb-win/src/update.rs)与 [Inno Setup 脚本](../../packaging/windows/floatbean.iss)通过五个参数协调退出和重启。

| 参数 | 谁处理，何时生效 |
| --- | --- |
| `/ABORTFILE=` | 主程序等待就绪满 60 秒时尝试写入中止标记并保留会话。安装器在 `InitializeSetup` 开头先检查此标记，若存在则删除标记并退出。 |
| `/READYFILE=` | 安装器完成权限初始化并通过中止检查后写入就绪标记。主程序收到标记才请求退出。授权取消或安装器提前退出时保留会话。 |
| `/WAITPID=` | 安装器按无符号 `Cardinal` 解析旧主进程 ID。取得进程句柄后用 `WaitForSingleObject` 最多等待 15 秒，让主程序和语言进程释放资源。超时后回到 `CloseApplications` 流程。 |
| `/FALLBACKEXE=` | 若已发就绪信号但安装未完成，`DeinitializeSetup` 在启用重启且原路径仍存在时，用 `ExecAsOriginalUser` 尝试重新启动原路径的程序。 |
| `/RELAUNCH` | 应用内静默升级显式请求重启。安装成功后 `[Run]` 用 `runasoriginaluser` 启动应用。普通静默安装不自动拉起应用。 |

就绪标记只表示可以交接。安装失败时能否重新启动应用，取决于原路径上是否仍有可执行文件。

[更新管理器](../../crates/floatbean/src/update.rs)收到就绪结果后保留安装包锁并设置 `exit_requested`。桌面控制器通过 `take_update_exit_requested()` 收到退出请求后才关闭编辑器、锁定贴图、清理会话并退出。创建工作线程失败时返回可重试的失败状态。

`UsePreviousPrivileges=yes` 沿用已有安装范围。识别为机器级安装时传 `/ALLUSERS`。便携目录没有 Inno 卸载器时传 `/CURRENTUSER` 和 `/DIR=`，保留原位置。

## 影响与验证

标记文件依赖目录可写和双方检查时序。中止标记只对尚未通过检查的安装器生效。重新启动原路径也无法恢复已经清理的内存会话。

[握手测试](../../crates/fb-win/src/update.rs)模拟拒绝、超时和就绪，[界面测试](../../crates/fb-ui/src/preferences/tests.rs)覆盖取消确认与退出请求。发布前用同一候选安装包复测授权拒绝、迟到授权、安装中断和成功重启。核对原会话是否保留、重启次数、安装路径和重启后的用户权限。
