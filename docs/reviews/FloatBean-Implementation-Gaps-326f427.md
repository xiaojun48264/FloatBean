# 浮豆 v1.0 实现与设计差距审查

审查对象为 `integration/all-issues` 的 `326f427`。依据为[软件设计文档](../FloatBean.md)及[软件架构设计](../architecture/FloatBean-Architecture.md)的当前版本。范围覆盖产品第 18、19 章的 26 项验收要求及相关架构约束。P1、P2 规划不计入缺口。未应用工作区里的补丁和草案。

**当前不宜发布。** 已具备 Rust 工作区、桌面事件循环、单实例、托盘、热键、DXGI 和 Windows 划词适配，以及一批可测试的领域逻辑。主要缺口集中在从入口到系统实际产生结果的过程。现有代码可能在未写入系统剪贴板时报告已复制并销毁编辑，且存在遮挡位置偏差、导出漏标注、临时文件误删问题。按[产品发布条件](../FloatBean.md#L485)，仅意外丢失编辑这一项就足以阻断发布。

**证据口径**　工作区执行 `cargo test --workspace --locked --offline` 共 225 项通过。另用仓库外临时程序调用当前库做了以下五项实验。其余判断来自生产代码调用路径。未启动桌面取景或读取用户选区，未执行完整 CI、交互式 R3 或安装包 R4。下文“未接入”指生产入口没有使用已有实现，“风险”指静态可达但尚未实机复现。行号以本次审查版本为准。

## 五个可复现的反例

| 设计要求 | 最小步骤 | 实测结果 |
|---|---|---|
| C02、P01 遮挡覆盖目标 | 用 24×24 全白图建立编辑器，调用 `select_crop(12,12,6,6)`，再对裁后预览左上角的局部矩形 `(0,0,6,6)` 加黑色遮挡。 | 操作返回成功，裁后图为 6×6，但编辑器范围仍为 24×24，黑色像素 **0/36**。库比较时加了原裁切偏移。UI 还把拖动映射到整块画布，未按实际图像区域换算。这个实验验证了局部坐标与原图坐标不一致，具体鼠标落点需在真机复核。见 [图像编辑 L326](../../crates/fb-image/src/editor.rs#L326)、[图像编辑 L351](../../crates/fb-image/src/editor.rs#L351)、[编辑器 L484](../../crates/fb-ui/src/editor.rs#L484)。 |
| C02 标注进入输出 | 对 24×24 白图的 `(2,2,16,16)` 加箭头，对比前后两次 `encode_png(masked_crop)`。 | PNG **逐字节相同**。箭头保留在标注列表里，编码器只读 RGBA。实色遮挡有独立的像素替换逻辑。见 [图像编辑 L370](../../crates/fb-image/src/editor.rs#L370)、[提交 L241](../../crates/fb-image/src/submit.rs#L241)。 |
| C03 只清理本次创建的临时文件 | 在独立临时目录预先创建含测试文本的 `sample.png.floatbean-tmp`，再导出 `sample.png`。 | 独占创建返回文件已存在，错误清理分支删除了预存文件。见 [提交 L145](../../crates/fb-image/src/submit.rs#L145)。 |
| L01 设计示例可翻译 | 直接向当前英译中引擎输入[产品示例](../FloatBean.md#L231)整句 `The request timed out. Please try again later.`，排除 OCR 影响。 | 调用以成功状态返回原英文，未得到“请求超时，请稍后重试。”见 [翻译 L409](../../crates/fb-language/src/translation.rs#L409)。 |
| S02 空历史禁用附加 | 在 0 秒写入一个有效内存读数，此后不采样，在第 61 秒为该设备的 `MemoryUsed` 开启快照会话。 | 60 秒内仅剩一个值为 `None` 的 `Gap`，`performance_enabled()` 仍为真。见 [指标 L486](../../crates/fb-metrics/src/lib.rs#L486)、[指标 L1501](../../crates/fb-metrics/src/lib.rs#L1501)。 |

## 架构实现偏差

### 1. 语言服务仍与桌面进程共用执行环境

[架构 L74](../../docs/architecture/FloatBean-Architecture.md#L74)、[架构 L94](../../docs/architecture/FloatBean-Architecture.md#L94) 允许离线桥复用协调器，要求生产走独立进程。桌面直接建立 `OfflineLanguageTaskProcess`，其 `submit` 同步调用翻译服务，再从内存队列取结果。仓库有语言二进制和协议测试，桌面没有启动并管理该子进程，模型卡死、超时回收、崩溃隔离及重启重试均未形成生产路径。见 [主程序 L913](../../crates/floatbean/src/lib.rs#L913)、[主程序 L1172](../../crates/floatbean/src/lib.rs#L1172)、[语言任务 L179](../../crates/fb-language/src/task.rs#L179)、[语言入口 L1](../../crates/fb-language/src/main.rs#L1)。

独立进程还有一处协议偏差。[架构 L365](../../docs/architecture/FloatBean-Architecture.md#L365) 要求在分配负载前核对代次。[语言服务 L488](../../crates/fb-language/src/lib.rs#L488) 先限制长度、分配并读取负载，[语言服务 L616](../../crates/fb-language/src/lib.rs#L616) 才核对 OCR 的代次。无效代次也会占用完整的读取和分配开销。

### 2. 真实抓屏元数据与取景校验脱节

[架构 L290](../../docs/architecture/FloatBean-Architecture.md#L290) 要求按会话确认隐藏、等待合成更新、筛除旧帧和受保护帧。[桌面 L326](../../crates/fb-ui/src/desktop.rs#L326) 在调用显示或隐藏后立即回执，[主程序 L291](../../crates/floatbean/src/lib.rs#L291) 忽略取景编号。[DXGI L220](../../crates/fb-win/src/capture.rs#L220) 传入帧信息结构，但未用返回值判定帧类型，[DXGI L349](../../crates/fb-win/src/capture.rs#L349) 把时间标成开始后 1 ms，沿用调用方拓扑代次，一律标为 `Ready`。因此 [取景 L358](../../crates/fb-image/src/capture.rs#L358) 的拒绝逻辑对这些情况缺少真实依据。旋转参数在 [DXGI L341](../../crates/fb-win/src/capture.rs#L341) 被丢弃，旋转屏需补标尺验证。这里没有证据证明实际泄露受保护画面。

DXGI 初始化失败时，[主程序 L1154](../../crates/floatbean/src/lib.rs#L1154) 回退到默认内存帧。[主程序 L340](../../crates/floatbean/src/lib.rs#L340) 按像素横纵坐标生成渐变图，[主程序 L1041](../../crates/floatbean/src/lib.rs#L1041) 仍可把它作为成功截图。应向用户报告取景不可用，禁止把测试图交给编辑和导出。

### 3. 五类指标和触发时刻快照未接入桌面

[架构 L219](../../docs/architecture/FloatBean-Architecture.md#L219)、[架构 L260](../../docs/architecture/FloatBean-Architecture.md#L260) 要求独立采样、入口记录 T 并冻结已发布历史。[指标 L611](../../crates/fb-metrics/src/lib.rs#L611) 有基于外部读数的计算和历史。[主程序 L984](../../crates/floatbean/src/lib.rs#L984) 的运行时没有采样器，桌面未见五类 Windows 读数来源或周期调度。[主程序 L851](../../crates/floatbean/src/lib.rs#L851) 在命令出队后才读时钟，以显示器编号作本地标签，历史固定为空数组。即使单独的快照测试通过，也不能从当前桌面导出 T 前 60 秒的设备曲线。

### 4. 预览和不可逆提交使用不同的数据

[架构 L316](../../docs/architecture/FloatBean-Architecture.md#L316)、[架构 L324](../../docs/architecture/FloatBean-Architecture.md#L324) 要求三种出口提交同一份已确认的合成像素，并在提交前重新核对版本。[主程序 L1439](../../crates/floatbean/src/lib.rs#L1439) 发布的是 `Composite`，[主程序 L766](../../crates/floatbean/src/lib.rs#L766)、[主程序 L789](../../crates/floatbean/src/lib.rs#L789)、[主程序 L812](../../crates/floatbean/src/lib.rs#L812) 各自重新取 `MaskedCrop`。预览默认追加显示器和“截图已捕获”，普通标注、译文和附加区却没有进入最终编码。[主程序 L1490](../../crates/floatbean/src/lib.rs#L1490) 的箭头、文字、画笔直接改编辑器，没有像遮挡一样重建合成预览。另见 [主程序 L616](../../crates/floatbean/src/lib.rs#L616)、[提交 L122](../../crates/fb-image/src/submit.rs#L122)。

[架构 L401](../../docs/architecture/FloatBean-Architecture.md#L401) 要求箭头变更保留合法译文。[图像编辑 L246](../../crates/fb-image/src/editor.rs#L246)、[图像编辑 L441](../../crates/fb-image/src/editor.rs#L441) 共用单一版本，新增箭头也会清除语言结果。编辑、编码、提交在同一工作循环串行执行，后到的取消或遮挡无法在正在执行的文件提交前推进版本。库内令牌检查不能单独证明 L03 成立。

### 5. 命令归属、取消与 UI 更新存在风险

[架构 L228](../../docs/architecture/FloatBean-Architecture.md#L228)、[架构 L404](../../docs/architecture/FloatBean-Architecture.md#L404) 要求保住取消和确认结果，按会话与版本判定归属。[编辑器 L25](../../crates/fb-ui/src/editor.rs#L25) 的编辑命令没有截图编号或创建时版本，[主程序 L1361](../../crates/floatbean/src/lib.rs#L1361) 固定会话号，[主程序 L1466](../../crates/floatbean/src/lib.rs#L1466) 在执行时才读取当前版本。排队的旧命令有作用于新截图的风险。取消与普通动作共用容量 2 的通道，队列满时取消也可能失败。[主程序 L1227](../../crates/floatbean/src/lib.rs#L1227)、[主程序 L1301](../../crates/floatbean/src/lib.rs#L1301)、[主程序 L1340](../../crates/floatbean/src/lib.rs#L1340) 还显示结果缓冲满时丢最早消息。

[主程序 L1435](../../crates/floatbean/src/lib.rs#L1435) 每次发布快照都会重新构造默认“选择”工具，并调用 [编辑器 L168](../../crates/fb-ui/src/editor.rs#L168) 的 `set_text_input`。该方法会再次排入 `SetText`，[桌面 L426](../../crates/fb-ui/src/desktop.rs#L426) 消费后又触发 [主程序 L1390](../../crates/floatbean/src/lib.rs#L1390) 发布快照。存在工具复位、无输入时反复刷新风险。[桌面 L398](../../crates/fb-ui/src/desktop.rs#L398) 还用状态文案的子串决定是否打开编辑器，业务正文可能被误判为控制消息。

### 6. 窗口、配置及隐私生命周期未贯通

[架构 L145](../../docs/architecture/FloatBean-Architecture.md#L145) 指定无主页外壳和可输入的独立编辑窗口。[桌面 L719](../../crates/fb-ui/src/desktop.rs#L719) 创建 480×320 主窗口，[桌面 L760](../../crates/fb-ui/src/desktop.rs#L760) 用覆盖层承载编辑器。[架构 L424](../../docs/architecture/FloatBean-Architecture.md#L424) 要求使用用户配置，[配置 L334](../../crates/fb-core/src/settings.rs#L334) 已有读写和迁移，桌面却从内存热键表和固定的单屏布局启动。见 [桌面 L725](../../crates/fb-ui/src/desktop.rs#L725)、[桌面 L766](../../crates/fb-ui/src/desktop.rs#L766)。

[架构 L417](../../docs/architecture/FloatBean-Architecture.md#L417) 要求清除或隐藏对应数据。[主程序 L566](../../crates/floatbean/src/lib.rs#L566) 清了工作线程的编辑器，但 [主程序 L1430](../../crates/floatbean/src/lib.rs#L1430) 遇到无编辑器时直接返回，未通知 UI 清空。[编辑器 L330](../../crates/fb-ui/src/editor.rs#L330) 隐藏仍保留像素和译文，[桌面 L537](../../crates/fb-ui/src/desktop.rs#L537) 可重新打开表面。[主程序 L589](../../crates/floatbean/src/lib.rs#L589) 和 [主程序 L308](../../crates/floatbean/src/lib.rs#L308) 直接把登记的表面全部恢复为可见，未按原有手动隐藏、全屏和锁屏意图恢复。未发现桌面锁屏、唤醒重枚举和主动恢复的完整事件路径。退出时 [主程序 L1251](../../crates/floatbean/src/lib.rs#L1251) 同步等待可能仍在等 UI 回执的工作线程，存在退出延迟风险。

### 7. 构建测量和回归条件不一致

- [架构 L478](../../docs/architecture/FloatBean-Architecture.md#L478) 要求合并时并行执行逻辑及界面检查。[CI L36](../../.github/workflows/quality.yml#L36) 起在一个作业内依次执行。[架构 L510](../../docs/architecture/FloatBean-Architecture.md#L510) 规定核心单测编入 Rune 则样本无效，但 [测量 L231](../../scripts/Measure-Build.ps1#L231)、[测量 L245](../../scripts/Measure-Build.ps1#L245) 在 Full 范围将所有包作为核心测试，[比较 L185](../../scripts/Compare-Build.ps1#L185) 允许例外，[基线 L2](../../docs/architecture/verification/results/production-baseline.csv#L2) 实际记录 47 个 Rune 单元。这属于测量场景混用，不能据此推断 `fb-core` 直接依赖 Rune。
- [测量 L18](../../scripts/Measure-Build.ps1#L18) 的临时副本不带 `assets`，[桌面 L639](../../crates/fb-ui/src/desktop.rs#L639) 编译时需要其中的 PNG。另有 [基线元数据 L38](../../docs/architecture/verification/results/production-baseline.json#L38) 锁文件摘要前缀 `1eb1ec11` 与本次工作区 `c7b79268` 不同，[比较 L86](../../scripts/Compare-Build.ps1#L86) 强制匹配锁文件。需要先补齐构建输入、按相同条件重建可比基线。此处是静态检查，未运行远端流水线。

## 产品实现偏差与 26 项验收映射

下表按验收编号归组。部分实现表示有可用组件，但仍有缺项。不同编号共享同一处原因时合并列出，不把缺少实机证据直接算成测试失败。

| 用例 | 结果 | 对照设计与实际行为 |
|---|---|---|
| I01–I03 | 部分实现 | [产品 L101](../../docs/FloatBean.md#L101)、[产品 L127](../../docs/FloatBean.md#L127) 要求常驻、悬停 300 ms、长按 400 ms、移出 450 ms 和分层 Esc。[状态机 L93](../../crates/fb-core/src/island.rs#L93) 有状态机，但 [胶囊 L78](../../crates/fb-ui/src/island.rs#L78) 的实际胶囊没有接入对应鼠标交互，CPU/GPU 默认是 `--`。标志画成圆点，标签均为白色，展开尺寸写成 984×180，缺少总览和详情。与 [产品 L304](../../docs/FloatBean.md#L304)、[产品 L500](../../docs/FloatBean.md#L500) 不符。纯悬停是否漏键需实测。 |
| I04 | 部分实现 | [产品 L106](../../docs/FloatBean.md#L106) 要求进度环、可点击的“查看译文”和约 2 秒后复位。[桌面 L398](../../crates/fb-ui/src/desktop.rs#L398) 传入文本状态和空进度，[胶囊 L115](../../crates/fb-ui/src/island.rs#L115) 直接绘制字符串，未见完成倒计时、打开对应结果或托盘找回。 |
| I05–I07 | 部分实现 | [产品 L266](../../docs/FloatBean.md#L266)、[产品 L273](../../docs/FloatBean.md#L273) 要求引导、设置、三种多屏位置和改键持久化。[桌面 L703](../../crates/fb-ui/src/desktop.rs#L703) 有单实例，[桌面 L748](../../crates/fb-ui/src/desktop.rs#L748) 有四个热键及冲突反馈。[桌面 L766](../../crates/fb-ui/src/desktop.rs#L766) 固定一块 1920×1080、100% 缩放的屏幕，只取第一个位置。缺少六项设置、预览、改绑与重启恢复。[桌面 L649](../../crates/fb-ui/src/desktop.rs#L649) 托盘也缺监控、翻译任务、暂停和设置。 |
| M01–M06 | 规则已实现一部分，桌面未接入 | [产品 L129](../../docs/FloatBean.md#L129)、[产品 L441](../../docs/FloatBean.md#L441) 要求五类总览、趋势、设备切换、缺失状态和热插拔。已有计算代码和注入读数测试，实际胶囊没有更新读数的调用，未见五类详情和设备选择界面。见架构第 3 项及 [胶囊 L59](../../crates/fb-ui/src/island.rs#L59)、[胶囊 L238](../../crates/fb-ui/src/island.rs#L238)。 |
| C01 | 行为偏离 | [产品 L197](../../docs/FloatBean.md#L197)、[产品 L221](../../docs/FloatBean.md#L221) 要求先冻结桌面，再从任意屏起选。[主程序 L830](../../crates/floatbean/src/lib.rs#L830) 固定选择首个输出中央的 1/4 宽、1/5 高。[DXGI L314](../../crates/fb-win/src/capture.rs#L314) 只复制目标矩形，编辑器无法选取其余区域。[编辑器 L368](../../crates/fb-ui/src/editor.rs#L368) 的预览最多为 32×24 色块，[编辑器 L484](../../crates/fb-ui/src/editor.rs#L484) 却按 700×440 整块画布映射，实际色块区为 668×320。 |
| C02 | 已复现偏差 | [产品 L209](../../docs/FloatBean.md#L209) 要求可微调选区、标注、撤销和一致输出。工具栏有箭头、画笔、文字、遮挡及撤销重做，但缺矩形、八个控点、标注移动和删除。[编辑器 L600](../../crates/fb-ui/src/editor.rs#L600) 的文字输入只显示宿主注入提示。标注丢失和坐标偏差见前两项实验。 |
| C03 | 已复现偏差 | [产品 L212](../../docs/FloatBean.md#L212)、[产品 L275](../../docs/FloatBean.md#L275) 要求用户选目录、处理重名、保存后继续编辑。[主程序 L1543](../../crates/floatbean/src/lib.rs#L1543) 写系统临时目录，[提交 L323](../../crates/fb-image/src/submit.rs#L323) 自动改名，[主程序 L773](../../crates/floatbean/src/lib.rs#L773) 成功后清空会话，[桌面 L412](../../crates/fb-ui/src/desktop.rs#L412) 隐藏编辑器。失败有保留编辑逻辑，但未提供重新选目录的流程，临时文件清理还会误删。 |
| C04、C02 的复制 | 系统输出缺失 | [产品 L219](../../docs/FloatBean.md#L219) 要求独立浮窗、跨屏缩放和第六张询问。[主程序 L420](../../crates/floatbean/src/lib.rs#L420) 的剪贴板只存一份 PNG，贴图只写内存映射。[主程序 L516](../../crates/floatbean/src/lib.rs#L516) 的 Windows 构造只换抓屏相关字段。[主程序 L1551](../../crates/floatbean/src/lib.rs#L1551) 仍报成功并结束编辑。[提交 L193](../../crates/fb-image/src/submit.rs#L193) 有数量限制，但 [主程序 L907](../../crates/floatbean/src/lib.rs#L907) 每次取景重建计数，无法管理跨会话的五张浮窗。 |
| L01 | 已复现偏差 | [产品 L231](../../docs/FloatBean.md#L231) 要求离线中英文 OCR 和双向翻译。[主程序 L461](../../crates/floatbean/src/lib.rs#L461) 按首像素或尺寸返回 `Hello`、空串或 `offline-ocr-WxH`，[语言服务 L434](../../crates/fb-language/src/lib.rs#L434) 的独立识别器也只返回空串或尺寸。[翻译 L409](../../crates/fb-language/src/translation.rs#L409) 依赖逐字查表，[翻译 L482](../../crates/fb-language/src/translation.rs#L482)、[翻译 L710](../../crates/fb-language/src/translation.rs#L710) 从同一张表生成考题与期望值。实际验证了表内匹配，未验证独立文本的翻译能力。 |
| L02 | 部分实现 | [产品 L235](../../docs/FloatBean.md#L235) 要求在来源窗口读取选区，无法获取时提供手输。[划词 L174](../../crates/fb-win/src/selection.rs#L174) 有密码检查和选区读取。[桌面 L584](../../crates/fb-ui/src/desktop.rs#L584) 经 [桌面 L549](../../crates/fb-ui/src/desktop.rs#L549) 先恢复主窗口再异步查询，存在来源焦点变化风险。未见可手输、切换语言、复制或钉住的结果卡。 |
| L03–L04 | 行为偏离 | [产品 L233](../../docs/FloatBean.md#L233)、[产品 L285](../../docs/FloatBean.md#L285) 要求现有选区复用、遮挡后重新识别、仅提取、失败重试和禁用不合格方向。[主程序 L1039](../../crates/floatbean/src/lib.rs#L1039) 先新取景，未等用户框选或遮挡就用合成图做 OCR，方向固定英译中。[桌面 L655](../../crates/fb-ui/src/desktop.rs#L655) 的翻译入口固定启用。取消与版本问题见架构第 4、5 项。 |
| S01–S02 | 桌面未接入，另有已复现规则偏差 | [产品 L241](../../docs/FloatBean.md#L241)、[产品 L254](../../docs/FloatBean.md#L254) 要求按 T 冻结、按需附加曲线和译文。[编辑器 L553](../../crates/fb-ui/src/editor.rs#L553) 没有勾选入口，快照始终为空。[合成 L373](../../crates/fb-image/src/compose.rs#L373) 固定输出宽度，[合成 L823](../../crates/fb-image/src/compose.rs#L823) 按字符编码生成点阵，到边界就停止，缺少可读的中文字形、窄图补边和长译文换行。空历史错误见第五项实验。 |
| P01 | 隐私风险 | [产品 L368](../../docs/FloatBean.md#L368)、[产品 L407](../../docs/FloatBean.md#L407) 限定选区保留范围及岛上提示内容。[主程序 L1404](../../crates/floatbean/src/lib.rs#L1404) 把完整译文写入状态，[桌面 L398](../../crates/fb-ui/src/desktop.rs#L398) 转发给 [胶囊 L131](../../crates/fb-ui/src/island.rs#L131)。词表未命中时可能直接显示原文。取消后 UI 仍持有旧截图，见架构第 6 项。未发现生产云翻译调用，未实测出站流量。 |
| A01 | 部分实现 | [产品 L209](../../docs/FloatBean.md#L209)、[产品 L310](../../docs/FloatBean.md#L310) 要求键盘完成框选、翻译和可访问的指标信息。[桌面 L597](../../crates/fb-ui/src/desktop.rs#L597) 的主窗口只处理 Esc，[编辑器 L484](../../crates/fb-ui/src/editor.rs#L484) 的取景依赖拖动。未见空格定点、方向键微调、文字输入层和完整翻译焦点流程。读屏、高对比度、200% 缩放需实机验收。 |
| Q01 | 证据不足 | [产品 L466](../../docs/FloatBean.md#L466) 要求原始性能样本、离线质量和 8 小时稳定性。当前工作区测试不能替代该证据。见下方发布记录。 |

**跨用例的编辑丢失问题**　[产品 L284](../../docs/FloatBean.md#L284) 要求再次按区域截图回到原会话，按截图翻译复用现有选区。[主程序 L1039](../../crates/floatbean/src/lib.rs#L1039) 对两种动作均调用同一取景方法，[主程序 L824](../../crates/floatbean/src/lib.rs#L824) 在尝试新取景之前就取消原编辑。即使新取景失败，旧编辑也无法恢复。[产品 L424](../../docs/FloatBean.md#L424) 要求有未保存内容时允许返回，[桌面 L846](../../crates/fb-ui/src/desktop.rs#L846) 的托盘退出直接结束应用。

## 发布验证与修复顺序

[安装生命周期](../reports/T18-install-lifecycle.md)、[桌面 R3](../reports/T19-desktop-r3.md)、[语言与隐私 R4](../reports/T20-language-privacy-r4.md)、[性能与稳定性](../reports/T21-runtime-performance.md)均列出受阻项目。[候选记录](../reports/T23-release-candidate.md#L7)结论为不发布。该记录中“已关闭”的语料、遮挡、旧票据等项目只获得部分组件证据。实际输出、误删与隐私问题仍需单独跟踪。[架构 L613](../../docs/architecture/FloatBean-Architecture.md#L613) 还要求 8 人试用、每项至少 7 人独立完成且误分享为零，未见对应实测材料。

1. **先保护编辑和隐私。** 修正重复取景、坐标与遮挡、误删临时文件、旧图残留、状态泄露、抓屏失败回退和窗口隐藏确认。将前述反例加入回归，另测重入、失败、锁屏与取消。
2. **再打通截图输出。** 统一预览与导出版本，接入系统剪贴板、另存和独立贴图。用另一应用粘贴、重新打开文件，逐像素核对遮挡和标注。真实提交前不能显示成功。
3. **补齐两条核心能力。** 接入设备采样、冻结曲线与灵动岛交互。接入独立语言进程、真实离线引擎、结果卡与独立质量评测。同步补齐设置、辅助功能与恢复流程。
4. **最后按同一安装物验收。** 修复构建样本输入和基线，再记录 Windows 设备矩阵、原片复核、安装升级回退、断网与出站观察、长稳和试用结果。保留首次失败证据。

合计七组架构偏差。影响最直接的是帧校验、版本归属及提交路径。产品侧覆盖全部 26 个用例的要求核对，最先需处理的是无提示丢失编辑、遮挡偏差和未实际完成的复制。以上分组不代表 26 次实机测试失败。
