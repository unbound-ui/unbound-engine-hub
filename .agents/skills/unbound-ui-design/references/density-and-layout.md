# 密度档位、材质层级与页面骨架（Density & Layout）

> 本分片是 `unbound-ui-design-guide` 的视觉与布局参考。设置页专属像素契约（`3px/5px` 卡缝、`1000px` 限宽、`28px` 双基线）见 `win11-settings-design`；图标分层色彩与 API 选型见 `<unbound-ui-root>/docs/icon-style-guide.md`。

## 1. 共享 Fluent 2 视觉基因（跨三档恒定）

无论应用选择哪一档密度，以下底座保持完全一致，确保同一生态下的多款桌面应用具备统一的家族感与肌肉记忆：

- **圆角阶梯（严格三值）**：
  - `0px`：紧贴窗口边缘的停靠区、画布视口、全宽分隔线。
  - `4px`：所有内联交互控件（按钮、输入框、下拉框、列表行选中底板、设置卡片、标签胶囊）。
  - `8px`：浮动容器与顶层浮层（`Flyout`、`MenuFlyout`、`ContentDialog`、`CommandPalette`、悬浮工具条、内容大卡片）。
- **字阶体系**：
  - 辅助/表头/状态栏：`12px`（次级前景色 `fg.muted`）；
  - 标准正文与控件标签：`14px`（主前景色 `fg.primary`）；
  - 统一分节标题：`14px` SemiBold（`font_size::BODY_STRONG` + `weight::SEMIBOLD`，已移除孤儿 `SECTION_TITLE`）；次级面板标题：`16px` SemiBold（`font_size::SUBTITLE`）；
  - 页面主标题：`20px–28px` SemiBold（仅用于 `Balanced` / `Spacious` 页顶）。
- **颜色与薄纱层级**：一律消费 `unbound_theme::Token` 语义令牌，严禁硬编码 RGB；悬停/按下反馈通过薄纱层叠加实现，确保浅色、深色、高对比度三主题自动一致。
- **焦点与反馈**：键盘焦点环统一外扩 `3px`、`2px` 宽 `Token::FOCUS_RING`；列表/导航当前选中项统一使用左侧 `3px × 16px` 强调色指示条（Selection Pill）。
- **图标分层**：遵循 `<unbound-ui-root>/docs/icon-style-guide.md` 的 T0–T4 体系（Chrome 默认 T0 单色，高频主命令栏克制使用 T1 主题双色，状态反馈 T2，文件/媒体实体 T3，顶层导航/品牌 Hero T4）。

## 2. 三档 Density Profile 详表

| 维度 | Compact（调试器 / 工程工具） | Balanced（媒体 / 文件工作台） | Spacious（轻量工具 / 设置 / 向导） |
| :--- | :--- | :--- | :--- |
| **设计目标** | 单位像素信息量最大化、零视觉噪点 | 兼顾多窗格信息密度与浏览呼吸感 | 低认知负担、清晰分组与易读性 |
| **基础步距网格** | `4px` | `4px` / `8px` | `8px` / `16px` |
| **控件默认高度** | `24px`（行内/工具栏）– `28px`（表单） | `28px`（工具条/树行）– `32px`（主控件） | `32px`（控件）/ `69–70px`（设置卡） |
| **同组元素间距** | `4px` | `4px`（紧密按钮组） / `8px`（常规控件） | `8px`（常规） / `12px`（表单项） |
| **区块/分节间距** | `8px`–`12px` | `12px`–`16px` | `20px`–`32px` |
| **面板内边距** | `6px`–`8px` | `8px`–`12px` | `16px`–`24px` |
| **窗口背景材质** | 全纯色低噪（`Solid`） | 顶栏/导航壳层 `Mica`，主内容区与视口纯色 | 壳层 `Mica` / `MicaAlt`，内容卡片半透薄纱 |
| **浮层/菜单材质** | 纯色微描边或克制 `Acrylic` | `Acrylic` + 解析阴影 | `Acrylic` + 解析阴影 |
| **图标色彩上限** | T0 单色 + T2 状态色（仅空态/品牌 T4） | Chrome 锁死 T0/T1，内容列表/网格允许 T3 | 顶层导航/Hero 用 T4，正文行严格 T0 |
| **列表/表格行高** | `24px`–`28px` | `28px`–`36px` | `40px`–`56px` |

### 选档防误判规则

1. **不要用 Spacious 间距去画工作台**：在媒体/文件工作台与调试器中套用 `16–32px` 留白或 `69px` 卡片会直接腰斩同屏信息量。
2. **不要在数据密集区铺 Mica/Acrylic**：代码、日志、3D 视口、图片缩略图、表格与曲线编辑器背后必须是纯色底板，避免桌面壁纸透色干扰色彩判断与对比度。
3. **同一应用允许局部升/降档**：例如 `Balanced` 工作台打开独立设置页时，设置页内部自动切换至 `win11-settings-design`（Spacious 卡片流）；工作台右侧属性检查器或底部日志抽屉可局部采用 `Compact` 密度。

### 四档分节密度契约（`SectionDensity` + `SectionStack`）

所有非设置页的分节视图（向导、发布说明、属性检查器、表单、任务列表与弹窗等）必须通过 `ViewBuilder::section_stack(key, SectionDensity::..., |stack| ...)`（`SectionStack` / `ContentSection`）托管间距，严禁在 `.gap(0.0)` 或等距 `col_stretch` 列中手拼裸分节标题与卡片。四档密度均通过编译期 `const` 断言强制锁定格式塔接近律（`section_gap >= 2.0 * header_gap`）：

| `SectionDensity` 档位 | 跨节间距（`section_gap`） | 标题下距（`header_gap`） | 项间距（`item_gap`） | 典型适用场景 |
| :--- | :--- | :--- | :--- | :--- |
| `SectionDensity::Compact` | `12px` | `4px` | `4px` | 紧凑侧栏检查器、工程属性面板 |
| `SectionDensity::Balanced` | `16px` | `6px` | `4px` | 常规表单、弹窗、任务列表 |
| `SectionDensity::Spacious` | `24px` | `8px` | `8px` | 向导页、宽敞内容页、发布说明 |
| `SectionDensity::Settings` | `32px` | `8px` | `3px` | Win11 24H2 设置页（经 `SettingsPage` 托管） |

## 3. 典型页面骨架范式

### A. Compact 工程/调试器骨架

```text
+------------------------------------------------------------------+
| TitleBar + MenuBar / Compact CommandBar (28–32px, Solid)         |
+----------------+--------------------------------+----------------+
| Left Tree /    | Primary Canvas / Viewport /    | Inspector /    |
| Pipeline /     | HexView / CodeEditor /         | PropertyGrid   |
| Resource List  | DataGrid (Solid, 0px radius)   | (Compact 24px) |
| (GridSplitter) |                                |                |
+----------------+--------------------------------+----------------+
| Bottom Dock: TerminalView / TimelineTrack / Log (collapsible)    |
+------------------------------------------------------------------+
| StatusBar (24px, T0 monochrome + T2 status badges)               |
+------------------------------------------------------------------+
```

- **布局容器**：外层用 `Dock` 或 `SplitView` + `GridSplitter` 支持面板拖拽缩放；高频切换的同级视图用 `TabView`（紧凑标签高度 `28px`）。
- **状态反馈**：帧率/内存用 `PerformanceMonitor` 或 `StatusBar` 内联指标，后台任务用 `TaskHud`，不弹模态框打断调试流。

### B. Balanced 多窗格媒体/文件工作台骨架

```text
+------------------------------------------------------------------+
| TitleBar + TabView (Mica)                                        |
| AddressBar / BreadcrumbBar + CommandBar + AutoSuggestBox         |
+---------------+---------------------------------+----------------+
| Navigation    | Main Content Area (Solid):      | Preview /      |
| TreeView      | GridView / ListView / TableView | Metadata /     |
| (200–260px)   | or Viewport2D / CustomViewport  | PropertyGrid   |
| (Mica/Subtle) | + floating CanvasToolbar (8px)  | (collapsible)  |
+---------------+---------------------------------+----------------+
| StatusBar (selection count, zoom Slider, view Switcher)          |
+------------------------------------------------------------------+
```

- **层次分离**：顶部标题栏与左侧导航栏承接 `Mica` 柔光壳层，中间主内容区切换为稳定纯色（`Solid`）衬托图片、视频与 3D 视口。
- **浏览持久化**：主文件列表、导航树与标签页滚动区必须按 `<unbound-ui-root>/docs/persistence-guide.md` 声明稳定 `PersistKey`，右键菜单与临时浮层声明 `Ephemeral`。

### C. Spacious 轻量工具 / 设置 / 向导骨架

```text
+------------------------------------------------------------------+
| TitleBar (Mica)                                                  |
+---------------+--------------------------------------------------+
| NavigationView| ScrollView (max content width 1000px)            |
| Left Pane     |   Page Title (24–28px)                           |
| (auto-collapse|   Optional InfoBar / Banner                      |
|  on narrow)   |   Section Header (16px)                          |
|               |     SettingsCard / SettingsExpander / Form       |
+---------------+--------------------------------------------------+
```

- **可读列宽**：正文卡片与表单区上限 `1000px`，宽屏下不无限拉伸以免视线扫视过长。
- **设置页转交**：若当前页面属于应用设置/偏好/扩展列表/更新页，直接转交 `win11-settings-design` 落实精确像素度量，不在本分片重复手写间距。

## 4. 工具栏肌肉记忆与零布局扰动铁律（Zero Layout Shift）

在高频使用的工作台与桌面工具中，空间位置的可预测性与视口几何的稳定性直接决定操作效率，所有页面与工具栏必须遵守以下三条布局铁律：

1. **固定前缀顺序与定宽锁定**：主命令栏与工具栏左侧的核心操作前缀（如新建、排序、查看、筛选、溢出菜单等高频入口）一经确立，其从左至右的排列顺序与占位宽度**永久锁定**。激活状态或已选计数必须通过不撑宽角标（`InfoBadge`）或内部柔底指示条呈现，严禁在激活后动态扩宽按钮宽度（例如 `90px → 112px`），避免右侧兄弟按钮发生横向坐标漂移，破坏用户肌肉记忆。**动作按钮加载态**同样适用：spinner 与文本间距统一 `6–8px`，且加载期间锁定按钮宽度或预留固定占位，避免推挤兄弟控件。
2. **上下文动态项一律尾部追加并优先溢出折叠**：随当前目录、选中模式或媒体类型动态出现的上下文入口（如音频比例切换、回收站专属操作、通道检视徽标等）必须统一追加在固定核心前缀**之后**、弹性空白（`spacer`）**之前**的尾部上下文槽中；当窗口宽度收窄时，尾部上下文项必须优先纳入溢出折叠菜单，绝不允许插入到核心前缀中间或最左侧。
3. **禁止用页内横幅或流内筛选芯片条下推内容区**：在画布、媒体库、文件列表等主工作区中，开启特定浏览模式（如扁平穿透）、多维筛选或后台扫描时，**严禁**在主内容区上方动态插入流内占位槽（如 `36–40dp` 文档流横幅或流内已选筛选芯片条）将侧栏、主画廊或右侧预览区整体向下推挤。此类非阻断状态控制与已选芯片回显必须脱离文档流，改用 **`FloatingSurface`**（`OverlayKind::FloatingChrome`）悬浮胶囊或收口至筛选浮层头部承载，并复用 `AvoidanceSession` 在窄视口下做确定性纵向错层（间距 `>= 8dp`），确保模式切换时主内容区保持 **`0px` 纵向布局扰动**。

## 5. 工具栏/右键复杂度硬预算与多视口拆分舞台规范

### 5.1 命令栏与右键菜单复杂度硬预算

高频工作台必须以克制的信息架构对抗菜单膨胀，以下两项为**硬上限**（超限须通过分组子菜单或溢出菜单收口）：

| 交互表面 | 顶层可见项硬上限 | 收口策略与明文禁令 |
| :--- | :--- | :--- |
| **主命令栏（`CommandBar`）** | 顶层常驻 **`<= 8` 项** | 核心高频动作固定在左侧前缀槽；同类次级动作收敛进 `DropDownButton` / `SplitButton` 或三点溢出菜单；窄窗溢出阈值由单一响应式规则统一管理，严禁多处硬编码碎片化像素阈值或预分配 20+ 顶层常驻槽位。 |
| **右键上下文菜单（`MenuFlyout`）** | 顶层动作 **`<= 12` 项** | 高频原子动作留顶层并配合理分组分隔线；低频、扩展、批量或二级分类命令一律折叠入嵌套子菜单；**严禁 30+ 项平铺式超长右键菜单**破坏扫描效率与单屏可视性。 |

### 5.2 多视口拆分舞台规范（Multi-Viewport Split Stage）

当工作台支持双视口/多视口并排浏览或对比（如双栏文件/图像/3D 对比舞台）时，布局必须遵守以下几何与退化契约：

1. **最小窗格尺寸硬底线**：每个独立视口窗格必须声明显式最小尺寸（常规主视口默认 **`>= 280px × 200px`**，紧凑检视器不低于 `200px × 160px`），拖拽 `GridSplitter` / `ContentSizer` 时严格钳制在安全区间内，杜绝任一窗格被压缩至控件重叠或画布不可读。
2. **窄窗确定性退化**：当可用内容区宽度不足以同时容纳各拆分窗格最小宽度之和（即 `available_width < sum(min_pane_width) + splitter_width`）时，自动退化为**单视口 + 顶/底部轻量切换器（`Segmented` / `TabView`）**或纵向堆叠布局；窗口重新拉宽后无损恢复多视口布局与各视口独立的滚动/缩放状态，严禁硬裁切内容或迫使主舞台出现外层横向滚动条。
3. **零壳层扰动与联动控制**：进入或退出多视口拆分态仅在主内容区内部重排，不得引发顶栏高度或侧栏宽度跳变；视口间同步缩放/平移（Sync）与独立模式切换保持显式轻量指示，不侵入内容绘制区。