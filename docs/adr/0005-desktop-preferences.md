# ADR 0005 开机自启区分用户设置和 Windows 实际状态

已采用 · 2027-01-01 · 实现基线 `7fd8915`

## 背景

用户能在任务管理器里禁用已注册的启动项。只看配置文件或启动命令会误报自启已生效。一次设置变更还可能同时涉及快捷键、注册表和磁盘文件，任一步均可能失败。

## 决策

开机自启默认关闭。[平台适配层](../../crates/fb-win/src/autostart.rs)只读写当前用户的启动项，无需管理员权限。以 `HKCU\Software\Microsoft\Windows\CurrentVersion` 为根，写入 `Run` 下的 `FloatBean` 值，程序路径带双引号。对 `Explorer\StartupApproved\Run` 下的同名值只读。

| 观察结果 | `LaunchAtLoginStatus` | 应用行为 |
| --- | --- | --- |
| 无可解析的启动命令 | `Disabled` | 设置要求自启时尝试注册当前程序。 |
| 命令可解析，未读到禁用标志 | `Enabled` | 启动时可同步当前程序路径。 |
| 命令可解析，系统标记为禁用 | `DisabledBySystem` | 保留用户偏好，在设置中提示 Windows 已禁用，不覆盖系统选择。 |

`startup_approved_disabled` 对非空 `REG_BINARY` 检查 `bytes[0] & 0x01 != 0`，成立时判为系统禁用。只有 Windows 适配层解释这一位，业务层只处理三种状态。

### 先应用系统变更，再保存设置

[DesktopPreferences::apply](../../crates/floatbean/src/desktop_preferences.rs)校验候选配置，记录旧的快捷键绑定和自启偏好。先改发生变化的快捷键，再更新启动项，最后保存设置文件。成功后才替换内存中的当前配置。

失败时，控制器尝试恢复已改动的启动项，按相反顺序恢复快捷键。恢复旧快捷键失败时，用户仍可从托盘重新绑定。注册表回滚也可能失败，这些操作不具备跨系统的原子性。

[界面字体](../../crates/fb-ui/src/preferences/general.rs)只影响 Rune 界面。字体名中的反斜线和引号先转义，再由 `Tx::set_font_families` 应用到所有窗口。无衬线字体回退到 `Inter`，等宽字体保留 `ui-monospace`。下拉菜单行为见 [ADR 0001](0001-rune-motion.md)。

## 影响与验证

设置页可能同时显示“已开启”和“已被 Windows 禁用”。两者分别表示用户意图和系统状态。更换 Windows 版本时应复核任务管理器的实际行为。

[注册表测试](../../crates/fb-win/src/autostart.rs)使用独立临时子键，覆盖启用、系统禁用和重复删除。[设置控制器测试](../../crates/floatbean/src/desktop_preferences.rs)用内存替身模拟保存失败。[界面测试](../../crates/fb-ui/src/preferences/tests.rs)验证自启开关和字体即时切换。热键冲突按[实机清单](windows-retests.md)复核 I07。
