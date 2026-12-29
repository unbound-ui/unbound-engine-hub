# 浮层与悬浮 Chrome 设计规范（Overlays & Floating Chrome）

> 本分片是 `unbound-ui-design-guide` 的浮层专项权威参考（承接 ADR-0060 / 0069 / 0085 / 0087 / 0100 / 0106 / 0109 / 0112 / 0113 / 0118 / 0126 / 0127）。面向下游桌面应用开发者提供五类官方浮层选型、材质与几何契约、交互矩阵、反模式拦截与合前验收清单；框架内部造浮层控件的编译期与测试门禁见 `fluent-control-design`。

---

## 1. 五类官方浮层分类决策树

所有脱离常规布局流的顶层界面必须严格落入以下**五类官方浮层**之一，严禁自建野生 Portal 或手写 Z 序补丁：

```text
这个顶层界面需要打断用户当前工作流吗？
├── 是：必须立即做出决策，或需要大面积专注表单/侧滑任务流
│   ├── 不可逆危险确认 / 必须明确二选一 ───────► ② 模态与停靠抽屉（StandardAlertDialog / ContentDialog）
│   ├── 常规阻塞对话框 / 复杂配置弹窗 ──────────► ② 模态与停靠抽屉（StandardModal）
│   └── 边缘滑出侧栏抽屉（左/右停靠）──────────► ② 模态与停靠抽屉（drawer_left / drawer_right，收敛为 StandardModal 停靠变体）
└── 否：不强制阻断，可随时返回主工作区
    ├── 由点击/右键触发的临时面板，点外部即关？
    │   ├── 右键菜单 / 三点溢出 / 嵌套命令 ────► ① 瞬态轻关闭弹层（MenuFlyout / CommandBarFlyout）
    │   ├── 下拉选项 / 搜索建议 / 就地二次确认 ► ① 瞬态轻关闭弹层（ComboBox / Select / Popconfirm）
    │   └── 锚定临时面板 / 筛选器 / 预览卡片 ──► ① 瞬态轻关闭弹层（Flyout / Popover）
    ├── 常驻或半常驻在视口上，不能抢焦点或挡 Tooltip？
    │   └── 画布浮岛 / 悬浮工具条 / 播控条 / 覆盖层 ► ③ 常驻与半常驻悬浮面（FloatingSurface / WindowContentOverlay / CanvasToolbar）
    ├── 瞬时状态回报（完成提示 / 缩放倍率 / 后台进度）？
    │   └── 非阻断顶层通知与状态指示 ──────────► ④ 顶层状态与反馈（NoticeHost / Toast / ScaleOsd / TaskHud）
    └── 悬停微提示 / 全局命令检索 / 锚点功能引导？
        ├── 悬停名称与快捷键提示 ──────────────► ⑤ 提示与引导（ToolTip）
        ├── Ctrl+K / Ctrl+P 全局键盘命令面板 ──► ⑤ 提示与引导（CommandPalette，声明式托管宿主）
        └── 锚点气泡说明 / 分步导览 ───────────► ⑤ 提示与引导（TeachingTip / Tour）
```

### 五类浮层通道与不变量总表

| 类别 | 官方组件 / 声明式入口 | `OverlayKind` | 默认 `ZBand`（硬分区） | 焦点与 `Esc` 策略 | Light-Dismiss | 抑制 Tooltip / 兄弟滚轮 | 默认 `OverlayMotionKind` |
| :--- | :--- | :--- | :--- | :--- | :--- | :--- | :--- |
| **① 瞬态轻关闭弹层** | `Flyout`、`MenuFlyout`、`CommandBarFlyout`、`ComboBox`、`Popconfirm` | `Popover` / `Menu` | `Popup`（`10_000..=49_999`） | `LightDismiss` / `EscapePolicy::Dismiss` | 是 | 是 | `PopupSlide` |
| **② 模态与停靠抽屉** | `StandardModal`、`StandardAlertDialog` / `ContentDialog`、`drawer_left` / `drawer_right` | `Modal` | `Modal`（`50_000..=59_999`） | `FocusTrapLevel::Modal` / 显式 `EscapePolicy` + `DefaultActionPolicy` | 仅可配置背景点击 | 是（裁剪背景 A11y） | `ModalScale` / `DrawerSlide` |
| **③ 常驻与半常驻悬浮面** | `ViewBuilder::floating_surface()`（`FloatingSurfaceDesc`）、`window_content_overlay()`、`CanvasToolbar` | `FloatingChrome` / `WindowOverlay` | `WindowOverlay`（`1_000..=9_999`） | **不抢焦点**、不消费默认 `Esc` | **否** | **否（严格共存）** | `Fade` |
| **④ 顶层状态与反馈** | `NoticeManager` / `NoticeHost`（`CompactPill` / `StandardCard` / `SystemBannerCard`）、`Toast`、`TabHoverPreviewCard`、`ScaleOsd`、`TaskHud`、`DragFeedbackHud` | `Toast` / `HoverPreview` / `FloatingChrome` | `TopMost` 低段（`60_000..=61_999`，`TaskHud` 默认 `WindowOverlay`） | **不抢焦点**、不消费默认 `Esc`；`HoverPreview` 保留命中热区且对外部点击级联透明 | **否** | **否（严格共存）** | `Fade` / `None` |
| **⑤ 提示与引导** | `ToolTip`、`CommandPalette`、`TeachingTip`、`Tour` | `Tooltip` / `Modal` / `Popover` | `TopMost` 高段（`ToolTip`，`62_000..=64_899`）/ `Modal`（`CommandPalette`）/ `Popup`（`TeachingTip`、`Tour`） | `ToolTip` 不抢焦且纯鼠标穿透；`CommandPalette` / `Tour` 接入 `OverlayManager` 焦点与 `Esc` 退栈 | 按子类 | `ToolTip` 否；其余是 | `Fade` / `ModalScale` / `PopupSlide` |

> **历史组件边界收口（ADR-0131）**：
> - **页内状态反馈统一使用 `InfoBar`（`AlertDesc`）与 `BannerDesc`**：历史 `Callout` 已零兼容层移除，页内多动作补救横幅直接由增强版 `AlertDesc` / `BannerDesc` 承担。
> - **历史 `Popup`（`PopupDesc` / `emit_popup*`）已物理移除**：瞬态锚定弹层统一使用 `Flyout`，常驻/半常驻悬浮面统一使用 `FloatingSurface`。
> - **历史 `Growl`、旧 `NotificationCenter` 与过渡期 `ToastHost`（`ToastHostDesc` / `ViewBuilder::toast_host`）均已物理移除**：顶层轻胶囊/通知卡/顶部系统状态栈统一归口 `NoticeManager` / `ViewBuilder::notice_host`，历史通知回看由内置 `NotificationHistoryStore` + `StandardModal::drawer_right` 抽屉接管。

---

## 2. 材质、圆角、阴影、自适应高度与内边距硬契约

### 2.1 表面材质与两 Pass 合成（ADR-0069 / ADR-0085 / ADR-0112）

- **唯一渲染入口**：所有浮层底板必须统一经 **`SurfaceChrome::overlay(rect, z)`** 输出，自动响应全局四档 `SurfaceStyle`：
  - **`Acrylic`（毛玻璃）**：启用单轮高精度 Dual-Kawase 模糊 + 明度混合 + 微噪点 + `1px` 高光描边，并执行 **两 Pass 精确预乘合成**（`backdrop_erase` + `backdrop_composite`），彻底杜绝透明 / DWM Mica 后景下底层锐利文字穿透漏字；
  - **`Translucent`（无模糊薄纱）**：保留通透透色感、零模糊 GPU Pass；
  - **`Solid`（不透明纯色）**：纯色实底 + `1px` 描边 + 解析阴影（同时作为高对比度与关闭透明效果时的零抖动回退态）；
  - **`Flat`（扁平纯色）**：实底 + 弱化阴影，纯靠明度阶梯与细描边分层。
- **顶部微高光令牌**：`SurfaceChrome` 默认联动 **`Token::SURFACE_TOP_HIGHLIGHT`** 输出顶部 `1px` 内沿微高光以强化悬浮立体层次；高对比度主题（`ThemeKind::HighContrast`）下自动置为透明禁用，业务层严禁硬编码白色高光线。
- **拖拽/缩放降级**：浮层处于拖拽或调尺寸过渡帧时，设置 `is_dragging_or_resizing = true`（自动经 `SurfaceOverride` 跳过实时模糊 Pass 保持 60fps），禁止手动拼接裸 `.opacity(...)`。

### 2.2 圆角、描边与 `OverlayElevationTier` 五档解析阴影阶梯

| 视觉维度 | 锁定规范（逻辑像素 DIP） | 说明 |
| :--- | :--- | :--- |
| **浮层外框圆角** | **`8.0 dp`**（`ACRYLIC_OVERLAY_RADIUS`） | 与内部控件 `4.0 dp` 圆角形成严格 2:1 嵌套比；停靠抽屉贴边侧可为 `0 dp` |
| **外框微描边与高光** | **`1.0 px` `Token::CARD_BORDER`** + **`Token::SURFACE_TOP_HIGHLIGHT`** | 浅/深色薄纱描边配顶部内沿微高光（高对比度下高光自动透明），严禁实色灰描边 |
| **`OverlayElevationTier::Tooltip`** | **`8.0 dp`** | `ToolTip` 轻量悬停提示 |
| **`OverlayElevationTier::Menu`** | **`18.0 dp`** | `MenuFlyout`、`ContextMenu`、下拉菜单 |
| **`OverlayElevationTier::Island`** | **`20.0 dp`**（`ACRYLIC_OVERLAY_SHADOW`） | `FloatingSurface`、常规亚克力浮岛与紧凑工具条 |
| **`OverlayElevationTier::Flyout`**（默认） | **`24.0 dp`** | `Flyout`、`Popover`、`TeachingTip`（含指示尖角） |
| **`OverlayElevationTier::Modal`** | **`40.0 dp`** + `Token::SCRIM` | `StandardModal`、`ContentDialog`、`StandardAlertDialog` |

> **紧凑悬浮工具条与双区模态托盘预设**：
> - **`FloatingSurfaceDesc::compact_toolbar(origin)`**：官方 **`36 dp`** 紧凑悬浮工具条预设（搭配 `compact_toolbar_button` 幽灵图标按钮与 `compact_toolbar_divider` 分隔线），自动继承 `OverlayElevationTier::Island`、`8.0 dp` 圆角与非阻断共存契约。
> - **`StandardModal` 双区底部沉降托盘**：存在结构化底部操作列表时，正文下方固定渲染顶部 `1px Token::DIVIDER` 分割线 + **`Token::SURFACE_SUNKEN`** 沉降操作托盘，统一拉开内容区与操作区层次。

### 2.3 三档语义内边距 `OverlayPaddingPreset`（ADR-0126）

所有浮层必须通过 `OverlayPaddingPreset`（或 `FlyoutPadding::from_preset(...)`）声明内容密度：

| 预设档位 | 精确内边距（`Edges`） | 允许适用场景 | 禁止滥用 |
| :--- | :--- | :--- | :--- |
| **`OverlayPaddingPreset::None`** | `0 dp`（`Edges::ZERO`） | **仅限**纯列表、菜单（`MenuFlyout`）或无边框媒体容器 | 禁止清零后再在内部子容器手写魔数 `padding` |
| **`OverlayPaddingPreset::Compact`** | 四周 **`4 dp`**（`Edges::all(4.0)`） | 悬浮工具条、胶囊、`FloatingSurface` 默认值、紧凑选项弹层 | 禁止用于长文本说明或复杂表单弹窗 |
| **`OverlayPaddingPreset::Comfortable`** | 左 **`16 dp`** / 右 **`14 dp`** / 上 **`12 dp`** / 下 **`12 dp`** | 表单、信息弹层、`Flyout` 默认值、模态对话框与停靠抽屉 | 禁止用于单行微工具条造成过度留白 |

### 2.4 非流式定位、自适应高度与可调尺寸作用域（ADR-0106 / ADR-0118）

- **单帧自适应测量**：由 Taffy 在同一帧内先测量声明式子树真实尺寸，再执行锚点翻转与视口安全区（默认 `safe_margin = 8.0 dp`）钳制；宽/高优先使用 `FlyoutSizing` 与 `FlyoutExtent::auto(...)`，**严禁硬编码经验高度上限**（如 `320 / 340 / 360 / 520 dp`）。
- **溢出滚动条对齐**：浮层内容超出视口可用高度时，内部启用 `ScrollView` 并将滚动条宿主边界贴齐浮层外框最右缘（不因右侧内边距内缩留白）。
- **可拖拽调尺寸与四级状态作用域**：支持用户调尺寸的 `Flyout` / `StandardModal` / 停靠抽屉通过 `ResizableSpec` 声明 `ResizeEdges`、`min_size` / `max_size`、`double_click_reset` 与 `UiStateScope`：
  - `Ephemeral`：关闭即失；
  - `Scoped { scope_id, key }`：随 Tab / Document 作用域存活，释放时级联清理；
  - `Session(String)`：仅进程生命周期内有效；
  - `Persistent(PersistKey)`：纳入 `PersistedUiStateSnapshot` 导出/水合（框架层严守零磁盘 I/O，ADR-0062）。

### 2.5 浮层视觉克制、Accent 实心预算与暗色亚克力不透脏（ADR-0127）

- **Accent 实心色块预算（整张浮层 / 每独立区块最多 1 个 `Token::PRIMARY` 主 CTA）**：
  - **唯一主 CTA 与自动降级**：仅主要提交、应用或确认按钮允许使用实心 `Token::PRIMARY` 底色 + `Token::ON_PRIMARY` 前景；`StandardModal` 双区底部托盘与操作栏内置单主 CTA 自动降级（`resolve_single_primary_variant`），若出现多余 `Primary` 动作将自动降级为 `Secondary`，确保整张浮层焦点唯一。
  - **多选/分段与工具栏开关**：`Segmented`、`ToggleSplitButton`、`AppBarToggleButton` 及工具栏/浮层内的激活态开关，统一采用 **`4.0 dp` 圆角柔底**（`Token::PRIMARY_SOFT` / `Token::NAV_SELECTED`）+ **`2px` `Token::PRIMARY` 底部指示条** + 正文/强调色前景，严禁整块满铺高饱和 `Token::PRIMARY` 实心色块。
  - **单选选项列表**：浮层内的单选档位、预设与历史记录列表统一走 **`ButtonDesc::list_item`**（`Token::NAV_SELECTED` 浅底 + 左侧 `3px` `Token::PRIMARY` 竖条 + `Token::TEXT_PRIMARY`），严禁将多个单选行写成 `ButtonVariant::Primary` 实心蓝框。
  - **禁止大药丸按钮进入桌面浮层（历史 `ButtonDesc::pill_filter` 已物理移除）**：桌面端工具栏、设置浮层与面板内选项组一律收敛为 `4.0 dp` 圆角分段控件、标准勾选框（行高 `>= 32 dp`）或 `list_item` 列表行，严禁手写大圆角药丸筛选组。
- **暗色 `AcrylicPreset::Transient` 防透脏配方与舒适内边距**：
  - 暗色主题（`ThemeKind::Dark`）下瞬态浮层叠加于高饱和彩色媒体或画布底图时，框架默认 `AcrylicRecipe::resolve(ThemeKind::Dark, AcrylicPreset::Transient)` 锁定 **`saturation = 0.85`**（严格 `<= 1.0`，禁止对彩色底图增饱和）、`tint_color` alpha = `0.28`、`luminosity_opacity = 0.78`，并联动 `SurfaceChrome::overlay` 将暗色 `fill_opacity` 抬升至 `0.38`（浅色维持 `0.30`），彻底消除暗黄或暗紫红浑浊透底，同时保持高对比度与关闭透明效果时回退 `SurfaceStyle::Solid` 的不变量。
  - 桌面设置浮层与信息弹层必须选用 `OverlayPaddingPreset::Comfortable`（`>= 16 dp` 主侧内边距、分节间距 `12 dp`），不得为压缩空间而误用 `Compact` 导致内容贴边。

### 2.6 对比舞台轻量悬浮 Chrome 与设置弹窗职责红线

- **对比舞台轻量悬浮 Chrome（单枚 `Segmented` 承载模式切换）**：
  - 双图、双媒体或多视口对比舞台的模式切换（如并排 / 卷帘 / 差值）统一收敛为**单枚悬浮 `Segmented` 控件**，经 `ViewBuilder::floating_surface()`（`OverlayKind::FloatingChrome`、`OverlayPaddingPreset::Compact`、`8.0 dp` 圆角）轻量浮置于舞台顶/底部安全区，严禁拆散为多枚独立切换按钮割裂视野。
  - 对比悬浮 Chrome 必须严格遵守非阻断共存不变量（不抢焦、不抑制 Tooltip、不截断画布缩放滚轮），并优先接入 `IdleAutoHideController` 在指针静止时淡出，将画面完全让渡给对比内容。
- **快捷设置弹窗（`Flyout` / Popover）vs 主设置页职责红线**：
  - **弹窗硬上限 `<= 8` 项**：锚定在工具栏或画布角落的快捷设置弹层**仅限承载高频、即时生效、直接作用于当前视口/工作区的瞬态控制项**（如网格/标尺、缩放拟合、密度、同步开关等），总交互项严格 **`<= 8` 项**、分组不超过 2 节。
  - **重配置一律归口主设置页**：凡涉及路径管理、快捷键绑定、外观主题全量配置、缓存/存储策略、账户同步或需多步表单填写的持久化偏好，严禁堆入快捷设置弹层制造与主设置页重复的双轨「迷你设置中心」；弹窗尾部仅保留 1 枚轻量跳转入口（如 `HyperlinkButton`「更多设置…」）直达遵循 `win11-settings-design` 的主设置页。

---

## 3. 定位、避让、共存、键盘会话与动效交互矩阵

### 3.1 锚点、视口翻转、标题栏安全区与独立分层不变量

1. **锚点有效性与首帧零滞后**：锚定弹层的锚点键必须对应当帧真实挂载节点或自锚定键，禁止依赖上帧缓存坐标或传入已卸载/幽灵节点键。
2. **窗口标题栏安全区与 `WM_NCHITTEST` 硬隔离**：
   - 应用内停靠抽屉（`drawer_left` / `drawer_right`）与内容浮层默认从**标题栏下沿开始停靠（`top inset = titlebar_height`）**，严禁覆盖系统窗口级最小化/最大化/关闭按钮；
   - 任何浮层或模态覆盖窗口区域时，`WM_NCHITTEST` / 命中测试必须严格拦截底层标题栏热区（如 `HTMAXBUTTON`），杜绝点击穿透最大化窗口或悬停误触 Windows Snap Layout 分屏悬浮窗。
3. **跨层互不避让与角落浮层独立性**：
   - 角落后台任务/通知浮层（`TaskHud` / `NoticeHost`）属于独立高层浮层，直接悬浮于页面内容上方，**严禁**因底层页面按钮/底栏而自动挪位避让，也**严禁**被页面分割线或普通流式控件绘制遮挡；其自身必须始终提供有效的隐藏/关闭能力，并通过底栏任务角标/通知入口或托盘提供可逆重开入口；
   - 不同浮层（例如右下角通知栈 vs 历史记录/工具栏弹出面板）之间**严禁**通过 `ExclusionZone` 互相挤压视口或导致滚动面板越滚越矮；`AvoidanceSession` 仅适用于**同层**常驻画布悬浮面之间的防重叠。
4. **指针空闲自动隐藏（`IdleAutoHideController`，ADR-0100）**：
   - 通过 `FloatingSurfaceDesc::with_idle_auto_hide(...)` 同步 `idle_opacity` 与 `idle_hidden`；
   - 淡出期间不突然释放避让占位（避免兄弟悬浮面跳动）；进入完全隐藏态（`idle_hidden = true`）时不挂载视觉与命中区，实现完全指针穿透；悬停、弹窗激活时自动抑制隐藏，并通过 `next_wake_in` 定时唤醒避免空转高刷。
5. **自适应视口 Chrome 布局与零重复工具条**：
   - 启用自定义创作者工具条时，必须隐藏/禁用重复的内置视口工具条，杜绝双条并存或仅靠遮盖隐藏；
   - 顶部浮动 Chrome 须相对于全局横幅（如更新横幅）底部动态下移并留出净距（如 `16px`），**严禁**写死窗口绝对 Y 坐标导致横幅出现时叠压；
   - 右侧抽屉/检查器展开时，右上角方向 Gizmo 与右下角比例尺等角标控件须自动左移避让（如保持 `12px` 净空），杜绝裁切遮挡。

### 3.2 Tooltip 与兄弟滚轮共存不变量（ADR-0060 / ADR-0100 / ADR-0126）

- **非阻断通道铁律**：凡 `OverlayKind::is_non_blocking() == true`（`FloatingChrome`、`WindowOverlay`、`HoverPreview`、`Tooltip`、`Toast`），`OverlayManager` 必须保证：
  - `blocks_tooltips() == false`：既不抑制宿主窗口控件的托管 Tooltip，也不抑制悬浮面自身内部图标按钮的托管 Tooltip；
  - `blocks_sibling_wheel() == false`：指针位于悬浮面之外时，底层画布与兄弟 `ScrollView` 滚轮事件正常投递。
- **阻断通道铁律**：`Popover`、`Menu`、`Modal` 激活时 `blocks_tooltips() == true` 且 `blocks_sibling_wheel() == true`，防止点击穿透或底层误滚动。

### 3.3 键盘会话、Esc 退栈、安全默认动作与无障碍（ADR-0087 / ADR-0109 / ADR-0113）

| 能力维度 | 硬性契约 | 典型用法 |
| :--- | :--- | :--- |
| **焦点陷阱与归还** | 模态与停靠抽屉必须启用 `FocusTrapLevel::Modal`（严格截断 `Tab` / `F6` 与外部聚焦）；关闭时通过 `ReturnFocusEntry` 自动恢复打开前焦点 | `StandardModal`、`drawer_left/right`、`CommandPalette` |
| **`EscapePolicy`** | `Dismiss` 关闭栈顶可关浮层；`StrongModal` **吞没 `Esc`**，既不关闭自身也绝不向下穿透关闭底层浮层 | 不可中断向导、强制确认框使用 `StrongModal` |
| **`DefaultActionPolicy`** | `None`（默认，复杂表单）、`Confirm(id)`（普通确认）、`CancelSafe(id)`（高危/破坏性确认，`Enter` 指向安全取消） | 删除/重置类 `StandardAlertDialog` 严禁无条件 `Enter` 确认 |
| **自动 `BringIntoView`** | 浮层内键盘移焦或列表高亮移动时自动滚入可见安全区，杜绝视口外幽灵焦点 | `MenuFlyout`、`ComboBox`、`CommandPalette` |
| **无障碍同源投影** | 活动模态必须自动裁剪背景无障碍子树（`modal` 隔离），菜单/下拉列表投影 `ActiveDescendant` 与 `pos_in_set/size_of_set` | 屏幕阅读器与键盘全闭环 |

### 3.4 `OverlayMotionKind` 语义动效与减弱动效退化矩阵（ADR-0126）

| `OverlayMotionKind` | 默认适用 `OverlayKind` | 含空间位移/缩放（`is_spatial()`） | `reduced_motion = true` 退化行为 |
| :--- | :--- | :--- | :--- |
| **`None`** | 高频 OSD / 静态状态面 | 否 | `None`（`0ms` 瞬切） |
| **`Fade`** | `FloatingChrome`、`WindowOverlay`、`HoverPreview`、`Tooltip`、`Toast` | 否 | 退化为 `None`（`0ms` 瞬切，`allow_spatial_motion = false`） |
| **`PopupSlide`** | `Popover`、`Menu`（`Flyout` / `MenuFlyout`） | 是 | 退化为 `None`（禁用位移，`0ms` 瞬切） |
| **`ModalScale`** | `Modal`（`StandardModal` / `ContentDialog`） | 是 | 退化为 `None`（禁用缩放，`0ms` 瞬切） |
| **`DrawerSlide`** | 边缘停靠抽屉（`drawer_left` / `drawer_right`） | 是 | 退化为 `None`（禁用滑入位移，`0ms` 瞬切） |

---

## 4. 高频反模式速查表（Anti-Patterns）

| 反模式（严禁出现） | 触发后果 | 正确替代方案 |
| :--- | :--- | :--- |
| **裸 `.portal_root()` 手拼浮层** | 绕过 `OverlayManager` 栈管理，导致 `Esc` 退栈失效、焦点丢失、Tooltip 互相遮挡或点击穿透 | 按五类分类改用 `ViewBuilder::flyout()`、`floating_surface()`、`modal(StandardModal::...)`、`drawer_left/right()`、`window_content_overlay()` |
| **魔法整数 `.z_index(999)` 或遗留 `FLOATING_ACRYLIC_Z_BASE`** | 破坏五段式 Z 域隔离，普通控件或滚动条穿透弹层，静态门禁直接阻断 | 统一消费 `ZBand::{Flow, WindowOverlay, Popup, Modal, TopMost}` |
| **手写 `Token::OVERLAY_BG` / `Token::SURFACE_RAISED` / 独立 `BackdropRequest` / 裸 `.opacity()`** | 切换 `SurfaceStyle`、浅深主题或高对比度时视觉割裂；透明 DWM 后景出现底层漏字 | 一律通过 `SurfaceChrome::overlay(rect, z)` 渲染底板 |
| **清零内边距后在内层手写魔数 `padding`（历史 `FlyoutPadding::Custom` 与 `StandardModal::{content_padding, radius, backdrop_blur}` 已物理移除）** | 导致同生态各浮层边距碎片化、滚动条与外框对齐失真 | 使用 `OverlayPaddingPreset::{None, Compact, Comfortable}` 与 `SurfaceChrome`；`None` 仅限纯列表/菜单/无边框媒体 |
| **伪锚定与硬编码经验高度上限（`320 / 340 / 360 / 520 dp`）** | 首帧静默裁剪或 1 帧滞后跳变；宽屏高屏下弹窗被人为截断出多余滚动条 | 绑定当帧真实挂载锚点键 + `FlyoutExtent::auto(...)` 单帧自适应测量 |
| **用非 Portal 容器或阻断弹层做常驻工具条/HUD** | 抑制全窗托管 Tooltip、劫持兄弟滚动区滚轮、点空白处误关常驻工具条 | 改用 `ViewBuilder::floating_surface()`（`OverlayKind::FloatingChrome`） |
| **把页内 `InfoBar` 当浮层弹窗，或手拼已物理移除的历史 `Popup` / `ToastHost`** | 语义错位且脱离现代材质与托管宿主治理 | 页内横幅用 `InfoBar`（`AlertDesc`）/ `BannerDesc`；弹层用 `Flyout`；顶层通知用 `NoticeHost` / `Toast` |
| **高危确认框无条件 `Enter` 确认或布尔 `Esc` 穿透** | 焦点在取消按钮或连发按键时误删数据；强模态按 `Esc` 穿透关掉底层弹层 | 显式声明 `DefaultActionPolicy::CancelSafe` 与 `EscapePolicy::StrongModal` |
| **浮层内滥用实心 `Token::PRIMARY` 或大药丸筛选按钮（历史 `ButtonDesc::pill_filter` 已物理移除）** | 多组开关/单选列表满铺刺眼亮色块，淹没主 CTA 层级并撕裂桌面几何一致性 | 每浮层/区块最多 1 个主 CTA；开关/分段走柔底 + 2px 指示条；单选走 `ButtonDesc::list_item` |
| **弹窗表单排版失序（说明挤在输入框右侧 / 长括号撞徽标 / 批量粘贴默认展开）** | 说明被挤压换行、标题与计数徽标碰撞、首屏被低频导入区淹没 | 弹窗表单采用结构化标签-控件布局；帮助说明放控件正下方；区块标题精简禁塞长括号撞上计数徽标；批量粘贴区默认折叠 |
| **窄视口自动折叠仅覆盖停靠栏而漏掉浮岛** | 浮岛式检查器在窄屏下持续常驻，遮挡核心画布与角落 Gizmo/控件 | 响应式折叠规则必须按面板语义角色统一覆盖 `Drawer`（停靠）与 `FloatingSurface`（浮岛）两种变体 |
| **设置弹窗膨胀为迷你设置中心（> 8 项）或对比舞台堆砌零散切换按钮** | 快捷弹层与主设置页双轨重复、认知过载；零散按钮遮挡对比画面 | 设置弹窗仅限高频即时项 `<= 8` 项，其余经单入口跳转主设置页；对比舞台模式切换收敛为单枚悬浮 `Segmented` |

---

## 5. 合前验收 Checklist

提交任何涉及浮层、菜单、模态、抽屉或悬浮 Chrome 的代码前，逐项核对：

- [ ] **五类归位清晰**：已对照第 1 节决策树落入五类官方浮层之一，页内状态走 `InfoBar`/`Banner`，顶层通知走 `NoticeHost`，未手拼已物理移除的历史 `Popup` / `ToastHost`。
- [ ] **通道、Z 域与零豁免门禁合规**：未出现裸 `.portal_root()`、魔法整数 `.z_index()` 或 `FLOATING_ACRYLIC_Z_BASE`；所有浮层均走标准声明式入口并落入正确 `ZBand`；`unbound-ui` 本仓 `scripts/check_overlay_hygiene.py` 已实现零历史豁免收口（`LEGACY_EXEMPTIONS == {}`，6 大核心目录全绿）。
- [ ] **统一材质渲染**：底板统一走 `SurfaceChrome::overlay`，零手写 `Token::OVERLAY_BG` / `Token::SURFACE_RAISED` / 独立 `BackdropRequest` / 裸固定透明度；暗色瞬态亚克力保持防透脏低饱和配方（`saturation <= 1.0`），在各 `SurfaceStyle` 与高对比度下均清晰可读。
- [ ] **Accent 预算与几何内边距**：单浮层/区块最多 1 个 `Token::PRIMARY` 主 CTA，禁止大药丸按钮进入桌面浮层（历史 `ButtonDesc::pill_filter` 已物理移除）；外框圆角 `8.0 dp`、`1px CARD_BORDER` 与标准解析阴影阶梯；设置/信息弹层使用 `OverlayPaddingPreset::Comfortable`（`>= 16 dp` 主侧留白）。
- [ ] **自适应高度与有效锚点**：无硬编码经验高度上限（`320/340/360/520 dp`）；锚点键指向当帧真实挂载节点，贴近视口边缘可自动翻转并钳制在 `safe_margin` 内。
- [ ] **非阻断共存不变量**：常驻/半常驻 `FloatingSurface` / `WindowContentOverlay` / `HoverPreview` / `Toast` 不抑制宿主与自身内部托管 Tooltip、不抢占焦点、不拦截兄弟滚动区滚轮；`HoverPreview` 位于 `TopMost` 低段（`60_000..=61_999`）且对外部点击级联透明、`Tooltip` 位于 `TopMost` 高段（`62_000..=64_899`）；接入 `IdleAutoHideController` 时完全隐藏态零命中穿透。
- [ ] **键盘、焦点与无障碍**：模态与停靠抽屉具备 `FocusTrapLevel::Modal`、焦点归还、显式 `EscapePolicy`、安全 `DefaultActionPolicy` 及背景无障碍裁剪；`CommandPalette` / `Tour` 接入 `OverlayManager` 退栈闭环。
- [ ] **动效与状态作用域**：声明了正确的 `OverlayMotionKind` 且在 `reduced_motion = true` 下退化为 `0ms` 瞬切；可调尺寸浮层通过 `ResizableSpec` 显式声明 `UiStateScope` 且零框架侧磁盘 I/O。
- [ ] **对比 Chrome 与设置弹窗红线**：对比舞台模式切换收敛为单枚悬浮 `Segmented`；快捷设置弹窗仅限高频即时项 `<= 8` 项，无与主设置页重复的低频持久化配置堆砌。
- [ ] **自适应视口 Chrome 与零重复工具条**：启用自定义工具条时已禁用重复内置视口工具条；顶部浮动 Chrome 随全局横幅动态下移留出净距（如 `16px`）且无硬编码绝对 Y；右侧抽屉/检查器展开时角标控件（Gizmo / 比例尺）自动左移避让（如 `12px` 净空）。