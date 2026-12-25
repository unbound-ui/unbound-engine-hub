# 控件选型决策树与近似控件对比（Control Selection）

> 本分片按**交互意图**索引 `crates/unbound-widgets/src/canonical.rs` 中的规范目录控件，并由 `scripts/check_design_guide_sync.py` 在 CI 中自动对账，确保所有控件名与框架源码实时一致。

## 1. 近似控件选型对比（高频易混边界）

### 布尔开关与即时动作

| 控件 | 适用意图 | 生效时机 | 反模式 |
| :--- | :--- | :--- | :--- |
| `ToggleSwitch` | 立即生效的物理开关语义（开启/关闭某项功能或模式） | 切换即刻生效 | 需要点击「保存/确定」才提交的表单项 |
| `CheckBox` | 表单多选、协议勾选、列表项批量勾选或三态父子勾选（桌面浮层内行高 `>= 32dp`） | 随表单提交或组合过滤生效 | 拿它替代设置页即时总开关，或压扁至 `24px` 以下 |
| `CheckBoxWithDescription` | 需要副标题解释后果的勾选框 | 同 `CheckBox` | 空间紧张的 `Compact` 工具条 |
| `ToggleButton` | 工具栏/面板上的模式锁定（如加粗、网格吸附、同步滚动），激活态须走柔底 + 指示条 | 切换即刻生效，靠柔底/指示条反馈 | 长表单中的普通布尔选项，或非主 CTA 满铺 `Token::PRIMARY` 实心块 |
| `RadioButton` / `RadioButtons` | 2–5 个互斥选项且需要同屏直接对比 | 选中即切换 | 超过 6 项仍铺开（应改用 `ComboBox`） |
| `Segmented` | 2–4 个短标签同级视图模式或过滤态切换（默认 `4px` 圆角柔底 `Token::PRIMARY_SOFT` + `2px` 指示条） | 切换即刻生效 | 选项文案过长导致截断，或手写大药丸按钮替代（历史 `ButtonDesc::pill_filter` 已物理移除） |
| `ComboBox` / `SelectDesc` | ≥3 项枚举或下拉单选（点击展开查看全部选项） | 选中即生效或随表单提交 | 用 `字段名: 当前值` 点击循环普通按钮或假开关轮询互斥枚举 |
| `NumberBox` / `Stepper` | 有界数值输入，须附校验反馈与单位后缀 | 校验通过后生效 | 静默吞错或无单位后缀 |

### 按钮家族与命令入口

| 控件 | 适用意图 | 典型位置与选型边界 |
| :--- | :--- | :--- |
| `Button` | 常规主/次要单步操作（`ButtonVariant::Primary` 实心主 CTA 每浮层/区块最多 1 个；单选列表走 `ButtonDesc::list_item` 浅底 + 3px 竖条） | 对话框底栏、表单、卡片右侧；异步加载态 spinner 间距 `6–8px` 且锁定按钮宽度防抖动；严禁将多个单选行写成 `ButtonVariant::Primary` 实心框 |
| `HyperlinkButton` | 跳转文档、外链或非破坏性辅助引导 | 页脚、说明文案旁、关于页 |
| `RepeatButton` | 按住连续递增/步进（如微调步进、缩放长按） | 数值微调器、帧步进 |
| `DropDownButton` | 按钮本身不执行动作，点击仅展开一组相关动作菜单 | 工具栏分类操作（如「新建 ▾」） |
| `SplitButton` | 左侧点击直接执行默认高频动作，右侧 `▾` 展开备选动作 | 「保存 / 另存为」、「运行 / 选择配置」 |
| `ToggleSplitButton` | 可锁定的主操作 + 右侧参数/变体菜单（选中态对齐 `AppBarToggleButton` 柔底 + `2px` 指示条） | 列表样式切换、穿透模式、画笔/滤镜开关 |

### 菜单、工具栏与快捷指令

| 控件 | 适用意图 | 选用边界与反模式 |
| :--- | :--- | :--- |
| `CommandBar` | 页面/面板顶部的核心操作栏，窄窗自动溢出至 `...` 菜单（核心前缀顺序与定宽永久锁定，上下文项尾部追加并优先折叠） | 配合 `AppBarButton`、`AppBarToggleButton`、`AppBarSeparator`、`AppBarElementContainer` 使用；严禁激活后扩宽按钮或动态插队 |
| `TabbedCommandBar` | 专业创作软件的多分类 Ribbon 式分组命令栏 | 仅当命令超过 20+ 且天然分功能域时使用 |
| `MenuBar` | 经典桌面应用顶栏菜单（文件/编辑/视图/帮助） | 适合 `Compact` 工程工具或快捷键密集型软件 |
| `MenuFlyout` | 右键上下文菜单、三点溢出菜单（含嵌套子菜单与 `SplitMenuFlyoutItem`） | 瞬态弹出，不常驻占空间 |
| `CommandBarFlyout` | 选中对象后浮现的紧凑图标栏 + 展开菜单（如图片/文本选中浮条） | 兼顾 3–5 个高频图标与低频菜单项 |
| `CanvasToolbar` | 悬浮在 2D/3D 视口边缘的 `8px` 圆角工具条（内部收口至 `SurfaceChrome::overlay`） | 视口内工具切换（平移/选择/标注）；自定义悬浮浮岛改用 `ViewBuilder::floating_surface()` |
| `CommandPalette` | `Ctrl+K` / `Ctrl+P` 键盘驱动全局命令与跳转检索（通过 `ViewBuilder::command_palette()` 托管焦点陷阱与 Esc 退栈） | 高级用户加速入口，不替代可见主导航 |
| `ShortcutBar` / `ShortcutHint` / `ShortcutManager` | 快捷键提示条、键帽提示与全局快捷键配置管理 | 辅助发现与自定义绑定 |
| `StatusBar` | 窗口底部 `24px` 常驻状态条（选中数、缩放、编码、状态灯） | 仅放只读指标与极轻量视图开关；遥测/告警去噪规范见 [visual-restraint-and-badges.md](visual-restraint-and-badges.md) |

### 工具栏开关、分段、单选列表与页内横幅选型边界

| 场景意图 | 推荐原语 / 控件 | 视觉与布局契约 | 严禁出现的反模式 |
| :--- | :--- | :--- | :--- |
| **工具栏布尔锁定开关** | `AppBarToggleButton` / `ToggleSplitButton` | `Token::PRIMARY_SOFT` 柔底 + `2px` `Token::PRIMARY` 底部指示条 + 高对比文本/图标 | 工具栏出现刺眼 `Token::PRIMARY` 满铺实心块，或切换后按钮扩宽导致兄弟按钮横移 |
| **浮层内多档/分段切换** | `Segmented`（`4.0 dp` 圆角） | 柔底滑块 + `2px` 指示条；自定义非预设值走 `Option<usize>` 避免误亮第 0 项 | 使用大圆角药丸按钮组进入桌面浮层（历史 `ButtonDesc::pill_filter` 已物理移除） |
| **浮层内单选预设/历史列表** | `ButtonDesc::list_item`（或 `ListView` 单选行） | `Token::NAV_SELECTED` 浅底 + 左侧 `3px` `Token::PRIMARY` 竖条 + `Token::TEXT_PRIMARY` | 使用 `ButtonVariant::Primary` 整行实心蓝框堆砌多个单选选项 |
| **工作区模式提示与页内横幅** | **FloatingSurface**（高频工作区）/ `InfoBar`（低频静态页） | 高频工作区用脱离文档流的底部/角落悬浮胶囊实现 `0px` 纵向推挤；`InfoBar` / `Banner` 仅用于静态页面流 | 在画廊/画布上方流内动态插入条件横幅或筛选芯片条下推主内容区 |

### 预览-编辑无缝融合态与控件反模式红线

1. **预览-编辑无缝融合态（Seamless Preview-to-Edit）**：
   - **默认直编、零模式按钮簇**：面向可写且体积在安全阈值内（建议 `<= 2 MiB`）的文本、代码、配置或笔记预览区，直接挂载单一可编辑的 `CodeEditor`（或 `TextBox` / `RichEditBox`）同时承担预览与编辑职责，**严禁**先套一层只读预览再在顶部常驻堆砌「编辑 / 撤销 / 重做 / 取消」四联按钮簇。
   - **按需显现脏态反馈**：未修改时保持零额外编辑铬层；仅当内容产生未保存变更（`dirty == true`）时，在顶栏尾部或角落条件显现极简「未保存 · 保存」指示与单步保存动作。
   - **大文件只读退化与键盘闭环**：超出安全阈值（如 `> 2 MiB`）或只读权限文件自动退化为流式只读视图并附轻提示；编辑态支持快捷键保存（Ctrl+S）与按 Esc 失焦返回列表/画布导航，失焦期间保留未保存缓冲区而不静默丢弃。
2. **明文禁止 `ButtonDesc::label("字段: 值")` 点击循环按钮**：
   - 所有互斥枚举或模式切换（如导航模式、着色模式、投影方式、排序依据）必须按选项数量选用 `Segmented`（2–4 项短标签）或 `ComboBox` / `SelectDesc`（>= 3 项枚举），**明文禁止**用 `ButtonDesc::label("字段: 值")` 做点击一次轮询下一项的伪选择器——此类按钮隐藏了总选项数与可选项列表，破坏可发现性与直接定位能力。
3. **明文禁止裸 ASCII 符号冒充图标**：
   - 工具栏、播控条、帧步进器与视口控制栏中，**明文禁止**使用裸 ASCII 符号（如 `|<`、`<`、`>`、`>|`、`+`、`-`、`x`）拼装按钮文本冒充图形图标；所有图标动作必须统一消费 `unbound-icons` 矢量图标资源（经 `PathIcon` / `SymbolIcon` / `FontIcon` 渲染）并配备语义化 `ToolTip`。

### 反馈、提示与浮层（打断程度从低到高；浮层契约见 [overlays-and-floating-chrome.md](overlays-and-floating-chrome.md)，L0–L5 克制谱系与 Badge/Tag 边界见 [visual-restraint-and-badges.md](visual-restraint-and-badges.md)）

| 控件 / 声明式原语 | 打断程度 | 适用意图 | 反模式与边界 |
| :--- | :--- | :--- | :--- |
| `ToolTip` | 零打断（悬停，提示与引导） | 图标按钮名称、快捷键提示、截断文本全称 | 塞入可点击链接或长段落 |
| `InfoBadge` | 零打断（角标） | 导航项未读数、工具栏按钮不撑宽激活计数、状态小圆点（瞬态可消除、同容器禁混用，详参 [visual-restraint-and-badges.md](visual-restraint-and-badges.md)） | 替代完整错误说明、常驻不可消除，或用文本拼入按钮导致扩宽 |
| `InfoBar` / `Banner` | 低打断（**页内**通知横幅，非浮层） | `InfoBar` 承载静态页面/设置页级通知与弹性修复动作；`Banner` 为**页内**通栏强调说明横幅 | 将页内横幅误当作锚定浮层弹窗使用；严禁硬裁切长错误日志（须换行或折叠附复制按钮）；主文案须走 i18n；禁引用当前页面不存在的“幽灵按钮” |
| `Banner` | 低打断（全局横幅） | 跨页面全局横幅公告（如离线模式、更新就绪） | 局部表单校验错误或高频工作区临时模式条 |
| **FloatingSurface**（`ViewBuilder::floating_surface()`） / **WindowContentOverlay**（`ViewBuilder::window_content_overlay()`） | 低打断（常驻/半常驻非阻断悬浮面） | 画布浮岛、悬浮工具条、扁平穿透控制胶囊、筛选回显胶囊、媒体播控条（`ZBand::WindowOverlay`，不抢焦、不抑制 Tooltip、不拦截兄弟滚轮，可选分层避让 AvoidanceSession 与空闲隐藏 IdleAutoHideController） | 用裸 `.portal_root()` 或阻断弹层手拼常驻悬浮条，或塞回文档流下推主内容 |
| **NoticeHost**（`ViewBuilder::notice_host()`） / **Toast** / **ScaleOsd** / `TaskHud` | 低打断（顶层状态与反馈） | **NoticeHost** / **Toast** 承载瞬时异步结果、多锚点通知栈与右侧历史抽屉；**ScaleOsd** 展示缩放倍率瞬时 OSD；`TaskHud` 展示常驻后台任务进度 | 必须用户做二选一决策的确认；历史 ToastHost（`ViewBuilder::toast_host`）已物理移除，严禁自造双轨通知宿主（统一走 **NoticeHost** / `StackedNotificationsBehavior`） |
| `TeachingTip` / `Tour` | 中打断（提示与引导） | `TeachingTip` 锚定具体控件旁的上下文气泡引导；`Tour` 接入浮层管理器 OverlayManager 执行分步功能导览 | 当作破坏性删除确认框 |
| `Flyout` | 中打断（瞬态轻关闭弹层） | 临时设置面板、筛选器、快速预览卡片（点外部即关，支持三档 `OverlayPaddingPreset::*` 与可调尺寸配置 ResizableSpec） | 复杂多步向导或不可丢弃的表单；**历史 Popup 已物理移除**（瞬态改用 `Flyout`，常驻改用 **FloatingSurface**） |
| `Popconfirm` | 中打断（锚点二次确认） | 列表行内轻量删除/重置的就地二次确认 | 高危不可逆全局操作（应用 `ContentDialog`） |
| `ContentDialog` / **Drawer**（`ViewBuilder::drawer_left()` / `ViewBuilder::drawer_right()`） / `Overlay` | 高打断（模态与停靠抽屉） | `ContentDialog`（含 **StandardModal** / **StandardAlertDialog**）用于不可逆危险确认与阻塞流程；左右停靠抽屉 **Drawer** 收敛为 **StandardModal** 停靠变体（共享 `FocusTrapLevel::Modal`、`EscapePolicy::*`、`DefaultActionPolicy::*` 与可调尺寸配置 ResizableSpec） | 常规成功提示或非关键信息；严禁高危确认框无条件回车确认 |
| `ProgressBar` / `ProgressRing` / `TaskHud` | 低打断（耗时操作进度与已耗时） | 所有耗时操作（扫描、导入导出、迁移、索引、远程拉取等）必须尽可能展示可见进度（`ProgressBar` / `ProgressDesc::circular` + 计数/百分比/阶段）；实在无法估算总量时，也必须展示旋转加载指示器（`ProgressRing` / 不确定进度，或设置卡 `SettingsIconSlot::spinner()`）+ **实时已耗时（elapsed time）** | 仅留静止文案或静态角标、缺少旋转指示器与实时已耗时的假死态 |

### 导航与多视图组织

| 控件 | 适用意图 | 典型场景 |
| :--- | :--- | :--- |
| `NavigationView` | 应用级主导航（左侧可折叠导航轨或顶部导航栏；配合 `ViewBuilder::navigation_content_host()` / `navigation_content_host_with_header()` / `navigation_scaffold_with_static_header()` 实现默认 `TransitionMode::SingleEnter` 方向自适应单页入场、外置固定静态 Header 锚点与 `MountPolicy::LazyKeepAlive` 保活） | 设置中心、多模块工具主壳层 |
| `TabView` | 同构多文档/多目录并行工作区（支持新建/关闭/拖拽；配合 `ViewBuilder::tab_content_host()` 默认采用 `TransitionMode::SingleEnter` 单页入场并支持显式 opt-in `TransitionMode::DualSlide` / `TransitionMode::CrossFade` 与作用域保活） | 浏览器式多标签工作台、多文件编辑器 |
| `SelectorBar` / `Pivot` | 同一页面内 2–6 个平级视图分片切换（不可关闭） | 详情面板的「属性 / 元数据 / 历史」分栏 |
| `BreadcrumbBar` / `AddressBar` | 层级路径展示与快速回溯（`AddressBar` 支持编辑直输路径） | 文件管理器、嵌套分类钻取 |
| `Frame` | 支持前进/后退栈的页面路由容器 | 二级设置页钻入、向导流程 |
| `PipsPager` | 少量分页指示圆点（配合 `FlipView`） | 轮播图、引导卡片页码 |
| `TitleBar` | 自定义窗口标题栏（集成搜索框、标签条或返回按钮） | 现代 Fluent 无边框窗口 |
| `StepBar / MorphingWizard` | 多步骤顺序向导进度与切换 | 安装器、导入向导、初始化配置 |

### 集合、表格与层次数据

| 控件 | 适用意图 | 选型边界 |
| :--- | :--- | :--- |
| `ListView` / `ListBox` | 单列垂直条目列表（支持单选/多选/虚拟化） | 文件详情行、搜索结果、侧栏列表 |
| `GridView` / `AdaptiveGridView` / `StaggeredPanel` / `StaggeredLayout` | 缩略图/卡片二维网格（瀑布流选 `StaggeredPanel` / `StaggeredLayout`） | 相册、素材库、图标库 |
| `ItemsView` / `ItemsRepeater` / `ItemsControl` | 自定义布局委托的高性能通用虚拟化集合 | 需自由切换列表/网格/瀑布流布局时 |
| `TreeView` / `HeaderedTreeView` | 层次化折叠目录树 | 左侧文件夹树、场景大纲、组件层级 |
| `DataGrid` / `TableView` / `DataTable` / `ExcelColumnFilterTable` | 多列结构化表格（排序、列宽调整、表头筛选） | 详表视图、日志表、数据检视；需 Excel 风格列筛选选 `ExcelColumnFilterTable` |
| `TreeTable` | 兼具树形展开与多列属性的数据表 | 性能剖析树、依赖树、带指标的资源层次表 |
| `SemanticZoom` | 分组数据宏观索引与微观列表快速缩放跳转 | 按首字母/月份分组的超长索引 |
| `FlipView` | 单项整页左右翻页浏览 | 图片灯箱、引导幻灯片 |
| `Timeline` / `PipelineView` / `OrbitView` | 事件时间线、流水线阶段图、环形轨道展示 | 构建阶段、版本历史、关系展示 |
| `Chart` / `Cartesian / Polar / Pie Chart Suite` | 折线/柱状/极坐标/饼图等数据可视化 | 统计面板、趋势与分布分析 |

## 2. 全分类快速索引（按交互意图反查）

- **基础输入（Basic Input）**：
  - 动作与选择：`Button`、`HyperlinkButton`、`RepeatButton`、`DropDownButton`、`SplitButton`、`ToggleSplitButton`、`ToggleButton`、`ToggleSwitch`、`CheckBox`、`CheckBoxWithDescription`、`RadioButton`、`RadioButtons`、`ComboBox`、`Segmented`、`Chip`、`TokenView`、`SwipeControl`
  - 数值、评分与取色：`Slider`、`RangeSelector`、`Stepper`、`RatingControl`、`ColorPicker`、`ColorPalette`、`ColorPickerButton`、`Eyedropper`、`ShortcutControl / KeyVisual`
- **文本与表单（Text & Form）**：
  - 文本展示：`TextBlock`、`HeaderedTextBlock`、`RichTextBlock`、`RichTextBlockOverflow`、`RichTextLine`、`MarkdownTextBlock`
  - 文本与结构化输入：`TextBox`、`PasswordBox`、`RichEditBox`、`AutoSuggestBox`、`RichSuggestBox`、`TokenizingTextBox`、`NumberBox`、`ExpressionNumberBox`、`PinInput`、`HotkeyInput`
  - 复合表单与设置项：`SettingsCard`、`SettingsExpander`、`CornerPreview`、`PropertyGrid`、`Cascader`、`QueryBuilder`、`Transfer`、`FileDrop`
- **日期与时间（Date & Time）**：
  - 单日期/范围：`DatePicker`（滚轮式，适合生日/固定日期）、`CalendarDatePicker`（带日历弹窗，适合近期日程）、`CalendarView`（内联月历）、`DateRangePicker`（起止区间）
  - 时间：`TimePicker`、`AnalogClock`
- **布局与容器（Layout & Containers）**：
  - 基础排版：`StackPanel`、`Grid`、`WrapPanel`、`WrapLayout`、`UniformGrid`、`UniformGridLayout`、`VariableSizedWrapGrid`、`RelativePanel`、`Canvas`、`CanvasLayout`、`CanvasView`、`DockPanel`、`DockLayout`、`Viewbox`、`AspectRatioBox`、`ConstrainedBox`、`Border`、`Divider`、`ContentPresenter`、`HeaderedContentControl`、`SwitchPresenter`、`LayoutTransformControl`
  - 分栏、折叠与停靠：`SplitView`、`TwoPaneView`、`GridSplitter`、`ContentSizer`、`PropertySizer`、`Dock`、`Expander`、`PanelStack`、`BladeView`、`FlipSide`
  - 装饰与空态：`EmptyState`、`Watermark`、`NinePatch`、`Shadow`、`DropShadowPanel`、`OpacityMaskView`、`AppWindow`
- **浮层、通知与悬浮 Chrome（Overlays & Floating Chrome，详参 [overlays-and-floating-chrome.md](overlays-and-floating-chrome.md)）**：
  - 瞬态轻关闭：`Flyout`、`MenuFlyout`、`CommandBarFlyout`、`Popconfirm`（历史 Popup 已物理移除）
  - 模态与停靠抽屉：`ContentDialog`、`Overlay`、**Drawer**（`ViewBuilder::drawer_left()` / `ViewBuilder::drawer_right()`）
  - 常驻/半常驻悬浮面：**FloatingSurface**（`ViewBuilder::floating_surface()`）、**WindowContentOverlay**（`ViewBuilder::window_content_overlay()`）、`CanvasToolbar`
  - 顶层状态与反馈：**NoticeHost**（`ViewBuilder::notice_host()`）、**Toast**、**ScaleOsd**、`TaskHud`、`StackedNotificationsBehavior`
  - 提示、引导与页内横幅：`ToolTip`、`CommandPalette`、`TeachingTip`、`Tour`；页内非浮层横幅：`InfoBar`、`Banner`、`InfoBadge`
- **状态、媒体与滚动（Status, Media & Scrolling）**：
  - 进度与负载：`ProgressBar`（确定/不确定线性进度，优先搭配计数/百分比/阶段）、`ProgressRing`（紧凑圆形解析矢量等待，兼作无预设默认回退；`ProgressDesc::circular` 支持确定/不确定环形进度，所有耗时操作无法估算总量时必须展示旋转加载指示器 + **实时已耗时（elapsed time）**，杜绝静止无反馈假死态）、`Shimmer`（结构化 `SkeletonPreset::*` 骨架占位，配合 `LoadingGateState::new()` 防闪烁门控）、`RadialGauge`、`PerformanceMonitor`、`TaskHud`、`Shield`、`MarqueeText`、`SplashScreen`
  - 图像与图标：`Image`、`ImageEx`、`ImageCropper`、`PersonPicture`、`AvatarGroup`、`FontIcon`、`SymbolIcon`、`BitmapIcon`、`PathIcon`、`ImageIcon`、`AnimatedIcon`、`AnimatedVisualPlayer`、`LottieVisualSource`、`RivePlayer`、`RadialGradientBrush`、`TileControl`
  - 媒体与外部宿主：`MediaPlayerElement`、`MediaTransportControls`、`CameraPreview`、`CaptureElement`、`WebView2`、`MapControl`
  - 滚动：`ScrollView`（首选现代滚动容器，配合 `ScrollPersistence`）、`ScrollViewer`、`ScrollPresenter`、`AnnotatedScrollBar`、`RefreshContainer`、`ParallaxView`
- **画布、节点图与专业工具（Canvas, Graph & DevTools）**：
  - 图形与视口：`Viewport2D`、`CustomViewport`、`SwapChainPanel`、`Minimap`、`Ruler`、`Gizmo`、`Magnifier`、`PixelInspector`、`InkCanvas`、`InkPresenter`、`GradientEditor`、`CurveEditor`、`NodeGraph`
  - 开发者与检视器：`CodeBlock`、`CodeEditor`、`TerminalView`、`HexView`、`TimelineTrack`、`MetadataControl`、`PipelineVisual`
  - 过渡与辅助：`TransitionHelper`、`HeaderedItemsControl`

## 3. 选型收尾自检

1. 若需要**自定义 2D/3D GPU 渲染画布**，选 `CustomViewport` / `Viewport2D` / `SwapChainPanel`，不要用普通 `Image` 逐帧重传。
2. 若需要**设置页条目**，统一选 `SettingsCard` / `SettingsExpander`，不要用 `Border` + `StackPanel` 手拼；需要承载全宽路径选择器或长文本输入框（`TextBox`）时，使用 `SettingsSection::full_width_card()` / `SettingsSection::full_width_card_with_action()`（或 `SettingsCardGroup::full_width_card()` / `SettingsCardGroup::full_width_card_with_action()`），上行放置图标、标题说明与可选右侧操作按钮，下行全宽内容槽自动遵循有图标 `59px` / 无图标 `17px` 左缩进（ADR-0079），严禁将全宽输入框塞进单行设置卡尾部槽位。
3. 若需要**任何浮层、抽屉、吐司或常驻悬浮工具条**，先核对 [overlays-and-floating-chrome.md](overlays-and-floating-chrome.md) 五类分类与反模式表：不把页内横幅当浮层、不手拼已物理移除的历史 Popup / ToastHost、顶层通知统一走 `ViewBuilder::notice_host()`、常驻悬浮面统一走 `ViewBuilder::floating_surface()`，且每张浮层/区块最多 1 个 `Token::PRIMARY` 主 CTA。
4. 若需要**状态反馈、角标、短标签或 `Shield` / `Chip` / `TokenView` 选型**，先核对 [visual-restraint-and-badges.md](visual-restraint-and-badges.md) 的 L0–L5 反馈谱系与语义边界，不把静态属性写成彩色大药丸。
5. 若控件内部有溢出或滚动行为，检查 `canonical.rs` 中对应的 `OverflowStrategy` 并按 `<unbound-ui-root>/docs/persistence-guide.md` 决定是否持久化滚动位置。