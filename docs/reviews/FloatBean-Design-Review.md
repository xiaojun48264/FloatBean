# 浮豆 FloatBean 设计与架构审查报告

审查日期 2026-12-26

## 1. 范围和总评

审查对象包括 [软件设计文档](G:/FloatBean/docs/FloatBean.md)、[软件架构设计文档](G:/FloatBean/docs/architecture/FloatBean-Architecture.md)、[验证说明](G:/FloatBean/docs/architecture/verification/README.md)、[回归矩阵](G:/FloatBean/docs/architecture/verification/regression-matrix.csv)、验证工程源码和根目录 README。

本次只新增本报告，没有修改原文档、源码、验证记录或 GitHub Issues。

产品设计已经覆盖灵动岛、五类性能指标、截图、标注、贴图、OCR、划词、截图翻译、带状态截图、设置、隐私和异常提示。架构的包依赖方向总体合理。现有材料仍是拟建工程规格，不能当作已实现产品。首要阻断项是离线翻译资源和质量契约、遮挡后的不可逆导出、真实 Windows 适配、权限与诊断边界，以及客户端验收尚未执行。

## 2. 已确认的产品口径

| 编号 | 口径 |
| --- | --- |
| Q1 | v1.0 只承诺和验收 Windows 11 x64 |
| Q2 | 标准安装后断网即可完成中英文 OCR、英译中和中译英 |
| Q3 | v1.0 不接入云翻译，不向外发送原文、译文、截图或性能数据 |
| Q4 | 当前编辑关联的旧译文和贴图在再次遮挡后立即失效，外部副本无法收回 |
| Q5 | 纯悬停不截获前台程序的 Esc，浮豆获得键盘焦点后才处理 Esc |
| Q6 | 运行时先建立实机基线。热构建中位数连续两轮同时增加超过 20% 和 100 ms 才阻止合并。隐私、正确性和稳定性是发布硬条件 |
| Q7、Q11 | 灵动岛支持主显示器顶部中央、鼠标所在显示器顶部中央、每个可用显示器各一枚三种模式。默认主显示器并持久化 |
| Q8 | 目标屏不可用时只在已确认可用的目标屏安全重选，不跨屏复用旧帧 |
| Q9、Q12、Q15 | 每个翻译方向使用 100 条固定语料，普通、错误提示、否定、数字、代码标识符各 20 条。关键项 100% 正确，整体至少 95%，关键错误或低于 95% 阻断对应方向 |
| Q10 | 遮挡或版本变化后，尚未完成文件、剪贴板和贴图提交的导出全部取消并清理。已完成的外部副本保留 |
| Q13 | 翻译质量未达标时仍交付普通截图、标注、遮挡和 OCR，隐藏或禁用翻译入口，不自动切换云端 |
| Q14 | 多屏设置只影响下一次灵动岛展示或下一次取景，不迁移正在进行的取景和编辑会话。显示器拓扑变化按安全重选处理 |

## 3. 仓库事实和实现状态

仓库没有生产桌面程序源码。现有 Rust 文件只有验证工程中的 core/src/lib.rs、ui/src/lib.rs 和 ui/src/main.rs。Cargo 工作区只有两个验证包，默认成员只有核心包。

已有证据是 17 项核心规则测试、3 项 Rune 内存验证、6 组构建实验，以及灵动岛抽象状态、可见性、设备代次、60 秒窗口、速率、票据、队列、隐藏回执、协议长度和遮挡像素替换测试。

尚未实现或尚无客户端证据的内容包括真实 Rune 事件循环、托盘、全局热键、焦点、DPI、多屏、锁屏、五类真实采集、DXGI 取景、编辑器、标注、撤销重做、贴图、文件和剪贴板提交、OCR、离线翻译模型、语言子进程、设置、诊断、安装、升级、回退、卸载、真实桌面验收、8 小时稳定性、辅助功能和用户试用。

回归矩阵的 26 条客户端用例全部仍为“未执行”，其中 8 条没有对应验证函数。验证说明明确附录没有启动真实桌面、注册系统热键、采集屏幕硬件或运行真实模型。

## 4. 问题清单和修改建议

严重度说明如下。P0 会阻断首版范围、隐私或数据正确性。P1 会造成实施分歧、回归缺口或用户可见故障。P2 影响可维护性和验证效率。

### P0-01 首版范围和技术基线冲突

产品文档把 Windows 11、Rust 和本地语言引擎写成建议，见[产品第 01 章](G:/FloatBean/docs/FloatBean.md#L30-L49)，并写着实机验证后再确定客户端技术方案，见[产品第 20 章](G:/FloatBean/docs/FloatBean.md#L452-L474)。架构已固定 Rust、Rune 和 Windows 11 x64，见[架构 D01](G:/FloatBean/docs/architecture/FloatBean-Architecture.md#L20-L40)。

建议把 Q1 写回产品基线，删除“再确定技术方案”的表述，改为“实机验证 Windows 11 x64 的能力和发布条件”。

### P0-02 云翻译与离线首版冲突

产品和架构仍保留云翻译确认页或可选路径，见[产品第 09、15 章](G:/FloatBean/docs/FloatBean.md#L207-L221)、[架构第 13 章](G:/FloatBean/docs/architecture/FloatBean-Architecture.md#L314-L337)。L01 和 P01 也仍把云翻译操作放进验收叙述，见[产品回归用例](G:/FloatBean/docs/FloatBean.md#L432-L450)。

建议首版只写本地 OCR 和本地双向翻译。P01 改为断网全流程和零出站请求，L01 改为标准安装、断网、双向本地翻译和资源校验。云端内容移入后续版本附录。

### P0-03 离线模型和质量契约不完整

架构只把 ONNX Runtime 写成候选，生产模型尚未指定，见[架构第 13 章](G:/FloatBean/docs/architecture/FloatBean-Architecture.md#L326-L330)。协议没有完整模型清单、资源版本、许可、加载错误和质量报告，见[架构第 14 章](G:/FloatBean/docs/architecture/FloatBean-Architecture.md#L338-L363)。

建议增加 OCR、分词、英译中、中译英模型、词表、许可证、SHA-256、大小、语言方向、最小内存和兼容协议版本。写入 Q9、Q12、Q15 的固定语料验收。未达标时保留截图、标注、遮挡和 OCR，隐藏翻译入口，不自动联网。

### P0-04 遮挡、版本和不可逆导出缺少单一提交契约

产品要求遮挡变化清空旧译文和预览，见[产品第 10 章](G:/FloatBean/docs/FloatBean.md#L236-L246)。架构只描述写文件和剪贴板前的检查，见[架构第 12 章](G:/FloatBean/docs/architecture/FloatBean-Architecture.md#L304-L312)。

建议为导出定义不可变预览键和提交状态机。遮挡、改文、改语言、改曲线或设置版本变化后，尚未完成的文件、剪贴板和贴图操作全部取消。编码、临时文件、剪贴板重试和贴图创建的每一步提交前重新检查截图、图层、译文和目标版本，取消时清理全部临时资源。

### P0-05 钉住结果和原会话失效范围未统一

产品把贴图和钉住译文写成独立副本，见[产品第 08、15 章](G:/FloatBean/docs/FloatBean.md#L201-L205)，架构也写成独立生命周期，见[架构数据清理表](G:/FloatBean/docs/architecture/FloatBean-Architecture.md#L392-L405)，但没有定义何时仍与原截图关联。

建议区分当前会话拥有的译文、钉住译文、钉住图片和外部副本。只有仍由当前会话控制且保留版本关联的对象在遮挡后失效。系统剪贴板、用户文件和其他应用中的副本只显示无法收回的提示。

### P0-06 Esc 设计和焦点策略冲突

产品把 Esc 写成胶囊立即收起，见[产品第 02、04 章](G:/FloatBean/docs/FloatBean.md#L55-L63)。架构却提出悬停时试验临时 Esc 注册，见[架构第 07 章](G:/FloatBean/docs/architecture/FloatBean-Architecture.md#L171-L192)。验证源码只覆盖抽象状态机，见[验证源码](G:/FloatBean/docs/architecture/verification/core/src/lib.rs#L231-L253)。

建议纯悬停使用非激活输入策略，不注册全局 Esc。只有主动唤起并获得键盘焦点的窗口处理 Esc。I03 要分别验收被动悬停和主动焦点两种场景。

### P1-07 多显示器设置和生命周期缺口

产品只描述顶部中央和取景屏幕，见[产品第 03、08 章](G:/FloatBean/docs/FloatBean.md#L77-L94)。架构描述坐标和拓扑，却没有三种岛位置模式，见[架构第 07 章](G:/FloatBean/docs/architecture/FloatBean-Architecture.md#L171-L192)。

建议增加 IslandPlacementMode，落实 Q7、Q11 和 Q14。拓扑变化只允许在已确认可用的目标屏安全重选，不复用旧帧。设置变化不迁移当前取景、编辑器或贴图。

### P1-08 数据模型没有表达完整版本关系

产品只列出 Capture、LanguageJob、Snapshot 和 Preferences 的最小字段，见[产品第 14 章](G:/FloatBean/docs/FloatBean.md#L317-L340)。架构的预览键又额外包含底图、图层、译文、曲线和输出选项，见[架构第 12 章](G:/FloatBean/docs/architecture/FloatBean-Architecture.md#L304-L312)。

建议补充 CaptureId、CaptureRevision、LayerRevision、LanguageInputRevision、TranslationRevision、ExportRevision、DeviceGeneration、Ticket、SnapshotCoverage 和 InvalidationReason。接口必须写明状态转换、错误模式、所有权、取消和提交顺序。

### P1-09 语言管道协议不足以互操作

架构定义了 40 字节帧头和消息类型，见[架构第 14 章](G:/FloatBean/docs/architecture/FloatBean-Architecture.md#L338-L363)。验证源码只覆盖部分帧头、长度、图像尺寸和遮挡替换，见[验证源码](G:/FloatBean/docs/architecture/verification/core/src/lib.rs#L130-L159)。

缺口包括握手结构、错误码、资源版本、文本规范化、最小长度、半帧、重复回包、取消确认、模型加载回执、超时名额释放和进程重启恢复。建议在 fb-wire 中写出版本化结构、端序、限额、状态转换和兼容策略，并以管道替身测试。

### P1-10 指标历史模型未覆盖全部质量信息

产品规定五类指标、缺失、暂停、设备切换和 60 秒窗口，见[产品第 05 至 07 章](G:/FloatBean/docs/FloatBean.md#L113-L177)。架构示例用单条 Sample 序列，见[架构第 09、10 章](G:/FloatBean/docs/architecture/FloatBean-Architecture.md#L221-L264)。

建议由 fb-metrics 唯一负责单位、差分、质量和窗口。定义 MetricKey、DeviceGeneration、SampleQuality、Coverage 和 HistoryQueryResult。fb-win 只返回原始计数器、能力和稳定设备标识。真实零值、缺失、预热、离线、不支持和无权限必须是不同状态。

### P1-11 模块方向合理，接口还不够深

架构提出八个生产包和依赖方向，见[架构第 03 章](G:/FloatBean/docs/architecture/FloatBean-Architecture.md#L66-L90)，但验证工作区只有两个检查包，见[架构第 23 章](G:/FloatBean/docs/architecture/FloatBean-Architecture.md#L562-L584)。

按 codebase-design 的深模块原则，fb-core 只暴露命令、事件、状态和不可变对象。fb-metrics 暴露历史查询。fb-image 暴露受版本保护的裁切、遮挡和合成。fb-win 只做 Windows Adapter。fb-ui 只处理输入转换和已提交状态渲染。fb-wire 只做协议。fb-language 只做本地语言进程。floatbean 只负责组合、生命周期和不可逆提交。每个接口都要写错误、所有权、取消、时序和性能特征。

### P1-12 取景隐藏确认仍是模型而非客户端契约

架构规定隐藏清单和合成更新等待，见[架构第 11 章](G:/FloatBean/docs/architecture/FloatBean-Architecture.md#L266-L287)。验证源码只覆盖最多 64 位的隐藏回执模型，见[验证源码](G:/FloatBean/docs/architecture/verification/core/src/lib.rs#L111-L127)。

建议把隐藏确认、合成帧确认、目标屏确认、旧帧失效、超时清理和窗口恢复写成事务接口。真实桌面验证不能靠固定休眠、黑帧判断或单个排除标记。

### P1-13 权限和异常需要稳定分类

产品给出用户提示表，见[产品第 17 章](G:/FloatBean/docs/FloatBean.md#L390-L410)。架构承认语言进程仍以当前用户身份运行，窗口排除捕获不能保证保密，见[架构第 02 章](G:/FloatBean/docs/architecture/FloatBean-Architecture.md#L42-L64)和[产品第 13 章](G:/FloatBean/docs/FloatBean.md#L303-L315)。

建议建立权限和异常错误码，区分拒绝、受保护、不可判定、超时、资源缺失、取消、只读目录、忙剪贴板和进程崩溃。每个错误码写明用户提示、是否可重试、是否产生诊断和是否允许降级。不自动提权、不静默联网、不读取密码框。

### P1-14 日志和诊断边界不够可操作

产品只允许模块、错误码、版本和耗时档位，见[产品第 15 章](G:/FloatBean/docs/FloatBean.md#L342-L355)。架构又建议记录阶段耗时、队列深度和资源峰值，见[架构第 16、17 章](G:/FloatBean/docs/architecture/FloatBean-Architecture.md#L392-L438)。

建议定义脱敏诊断事件、schema 版本、关联 ID、日志级别、轮转、大小、导出格式和清除策略。诊断不写正文、译文、路径、窗口标题、网卡地址和像素。生产诊断和性能 benchmark 分开。

### P1-15 异步任务、崩溃和队列恢复不一致

产品写着语言进程崩溃只影响当前任务，见[产品第 13 章](G:/FloatBean/docs/FloatBean.md#L303-L311)。架构又把进程重启后的未关闭来源重试写成待明确，见[架构第 08、15 章](G:/FloatBean/docs/architecture/FloatBean-Architecture.md#L194-L218)。

建议进程重启递增 epoch，旧票据全部失效。默认不自动重试未开始任务，保留输入并提供明确重试。释放执行名额和接收业务结果必须分开判断。

### P1-16 配置迁移和热键切换缺少事务边界

产品规定新键注册成功后才释放旧键，配置损坏要回退，见[产品第 11、17 章](G:/FloatBean/docs/FloatBean.md#L248-L272)。架构规定副本迁移后替换，见[架构第 16 章](G:/FloatBean/docs/architecture/FloatBean-Architecture.md#L406-L416)。

建议采用候选配置、校验、资源试注册、原子替换、失败回滚五步流程。热键注册失败不得改变配置。测试 JSON 损坏、迁移失败、热键冲突、注销失败、进程中断和磁盘只读。

### P1-17 回归矩阵没有形成验收闭环

验证说明记录 17 项核心测试和 3 项 Rune 测试，客户端验收仍待实现，见[验证说明](G:/FloatBean/docs/architecture/verification/README.md#L1-L20)。26 条产品用例全部未执行，8 条没有验证函数，见[回归矩阵](G:/FloatBean/docs/architecture/verification/regression-matrix.csv#L1-L27)。

建议为每条用例增加状态、最早发现层级、设备和权限前提、操作步骤、证据文件、首次结果、复测结果、责任模块和阻塞原因。R0、R1 通过不得替代 R3、R4 通过。P0 隐私、遮挡、旧结果覆盖和主流程崩溃问题阻断发布。

### P1-18 视觉回归标准不能直接执行

产品给出原片帧号和尺寸估值，见[产品第 21 章](G:/FloatBean/docs/FloatBean.md#L478-L494)。架构规定关键帧和热区，但像素容差仍待评审，见[架构第 20 章](G:/FloatBean/docs/architecture/FloatBean-Architecture.md#L510-L518)。

建议固定字体、DPI、主题、渲染后端和录制方式，分别定义轮廓、顶部锚点、宽度、稳定位置、热区、回弹和收起空白区域容差。保留旧图、新图、差异图和批准原因。

### P1-19 性能目标、基线和阻断规则没有拆开

产品给出运行时 P95 和稳定性目标，见[产品第 16 章](G:/FloatBean/docs/FloatBean.md#L365-L387)。架构明确这些数字尚无客户端实测值，见[架构第 17 章](G:/FloatBean/docs/architecture/FloatBean-Architecture.md#L418-L438)。验证工程只测验证包和链接样本，见[验证说明](G:/FloatBean/docs/architecture/verification/README.md#L1-L20)。构建对比脚本默认只警告，只有 FailOnSlowdown 参数才失败，见[Compare-Build.ps1](G:/FloatBean/docs/architecture/verification/Compare-Build.ps1#L66-L85)。

建议分成发布硬条件、运行时实机基线和 Q6 的编译性能门槛。把验证工程耗时标为验证工程基线，不标为客户端性能。CI 中固定比较步骤，重复越线才阻断合并。

### P2-20 安装、升级、回退和资源完整性尚未实现

产品把安装、升级、卸载和回退列为发布条件，见[产品第 20 章](G:/FloatBean/docs/FloatBean.md#L452-L474)。架构列出了兼容组合和回退要求，见[架构第 24 章](G:/FloatBean/docs/architecture/FloatBean-Architecture.md#L586-L607)。仓库没有安装工程、生产二进制或发布流水线。

建议增加安装物清单和版本兼容矩阵，把主程序、语言进程、模型、协议、默认配置和资源校验作为一个可回退组合。测试全新安装、原位升级、升级中断、回退、卸载、旧设置迁移和模型缺失。

## 5. 功能状态摘要

| 功能 | 当前状态 |
| --- | --- |
| 灵动岛状态规则 | 核心模型已测，真实 UI 未实现 |
| Rune Overlay、托盘、热键接口 | 编译和内存样例已测，真实桌面未实现 |
| 五类性能采集 | 未实现 |
| DXGI 取景、多屏、隐藏确认 | 未实现 |
| 标注、遮挡、撤销重做、贴图和导出 | 未实现 |
| OCR 和离线翻译 | 未实现 |
| 划词翻译 | 未实现 |
| 带状态截图合成 | 快照规则已测，真实合成未实现 |
| 设置、迁移和诊断 | 未实现 |
| 安装、升级、回退和卸载 | 未实现 |
| 26 条客户端验收 | 全部未执行 |

## 6. 推荐修改顺序

### 第一阶段，收敛规格

1. 把 Q1 至 Q15 写回两份文档和回归矩阵
2. 删除首版云翻译路径，增加零出站请求验收
3. 固定离线模型资源清单和质量门槛
4. 固定多屏模式、设置生效时机和安全重选
5. 固定遮挡、版本、钉住对象和不可逆导出模型
6. 固定 Esc、焦点、热键所有权
7. 补齐协议、错误码、日志 schema 和配置事务契约

### 第二阶段，验证高风险 Adapter

1. Windows 多屏、DPI、焦点、托盘、热键和隐藏取景
2. CPU、GPU、磁盘、网络设备标识与缺失值
3. 语言进程握手、半帧、超时、取消、崩溃和重启
4. 离线模型资源许可、安装完整性、冷启动和质量
5. 文件、剪贴板和贴图的不可逆提交竞态

### 第三阶段，建立真实回归闭环

1. 建立生产 Cargo 工作区和正式模块
2. 将 R0 至 R2 测试迁入正式接口
3. 建立 R3 Windows 交互会话
4. 建立 R4 安装、升级、性能、稳定性和语言质量测试
5. 将 26 条用例逐条从“未执行”推进到有证据状态
6. 在 CI 中接入依赖图检查、全工作区测试、构建性能复测和发布阻断规则

## 7. 结论

两份文档的产品方向一致，架构分包方向合理，验证工程证明了一组规则模型和 Rune 编译接口。文档还不能作为首版可直接开发和验收的完整规格。先解决 P0-01 至 P0-06，再补齐 P1-07 至 P1-19 的契约和测试闭环，才能进入稳定实现阶段。

本次审查没有修改原文档、源码、验证结果或 GitHub Issues。
