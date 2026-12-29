# unbound-ui 下游设计决策指南（When-to-Use）

本技能是下游应用消费 `unbound-ui` 时的**组装与选型总路由**。严禁一次性全量加载所有文档——先定密度档位，再按当前任务场景**只读 1–2 个分片**。

> **跨目录路径约定**：当本技能以符号链接/联接投影到下游仓 `.agents/skills/unbound-ui-design-guide/` 时，相对链接仅用于本目录内分片；指向框架仓库根目录的单点文档统一以 `<unbound-ui-root>/...` 标出（在 `unbound-ui` 本仓为 `.`，在下游应用仓通常为 `submodules/unbound-ui`）。

## 第一步：先定密度档位（Density Profile）

所有应用共享同一套 Fluent 2 视觉基因（圆角 `4px`/`8px`、语义 Token、无硬编码 RGB、T0–T4 图标克制分层），但间距、控件高度与材质层级必须按应用定位落入三档之一：

| 档位 | 适用应用形态 | 间距阶梯 | 控件高度 | 材质层级 |
| :--- | :--- | :--- | :--- | :--- |
| **Compact** | 工程/图形调试器、日志检视器、高频属性工具 | `4px` 微距（组内 `4px` / 节间 `8–12px`） | `24–28px` | 全纯色低噪（`Solid`），禁用大面积透明材质 |
| **Balanced** | 文件/媒体/3D 多窗格工作台、创作型主界面 | `4 / 8px` 步距（组内 `4–8px` / 节间 `12–16px`） | `28–32px` | 顶栏/壳层 `Mica` + 主内容区纯色，浮层 `Acrylic` |
| **Spacious** | 轻量独立工具、向导页、设置与偏好页 | `8 / 16px` 呼吸距（节间 `16–32px`） | `32px`（卡片 `69–70px`） | `Mica` / `MicaAlt` 壳层 + 卡片流 |

## 第二步：按场景路由（单次任务仅读 1–2 片）

| 你正在做什么 | 必读目标（仅读对应条目） | 说明 |
| :--- | :--- | :--- |
| 规划页面骨架、间距、圆角、材质层级或验证三档密度 | [density-and-layout.md](references/density-and-layout.md) | 共享基因 + 三档像素步距、页面骨架与零布局扰动 |
| 按交互意图挑选控件，或纠结近似控件选哪一个 | [control-selection.md](references/control-selection.md) | 交互意图决策树、分类索引与近似控件对比 |
| 设计弹层、菜单、模态、停靠抽屉、悬浮工具条/HUD 或 Tooltip | [overlays-and-floating-chrome.md](references/overlays-and-floating-chrome.md) | 五类官方浮层、材质/内边距、Accent 预算与交互硬契约 |
| 设计或审查通知、Toast、InfoBar、弹窗去重防滥用或耗时任务进度条（实时速率、多阶段双层进度） | [notifications-and-progress.md](references/notifications-and-progress.md) | 四步定性决策树、单一反馈源/同源去重、实时速率与双层进度条规范 |
| 设计状态反馈、徽标/角标、表格/状态栏/设置页去噪或核对色彩/排版/圆角克制 | [visual-restraint-and-badges.md](references/visual-restraint-and-badges.md) | Calm/Neutral-First、L0–L5 反馈谱系、`InfoBadge`/Tag 边界与三大去噪范式 |
| 设计/改造设置页、设置卡片、应用/扩展列表或更新页 | 技能 **`win11-settings-design`** | 设置页唯一像素级真源（直接转交，不重复复写） |
| 决定图标是否上色、选单色/双色/多色或 `unbound-icons` API | `<unbound-ui-root>/docs/icon-style-guide.md` | T0–T4 五层图标色彩决策矩阵真源 |
| 为滚动区或视图接入跨重启状态持久化与延迟水合 | `<unbound-ui-root>/docs/persistence-guide.md` | `ScrollPersistence` 与水合票据真源 |
| 为多标签/导航切页接入方向自适应转场、保活与防闪烁加载态 | `<unbound-ui-root>/docs/adr/0110-content-transition-host-scoped-freeze-and-loading-gate.md` | 内容切换宿主、`ScopedFreeze` 与加载门控真源 |
| 在框架内新建/改造控件、对齐 WinUI 3 24 态或浮层/能力门禁 | 技能 **`fluent-control-design`** | 框架造控件与编译期/静态门禁真源（非下游组装） |

## 组装红线（所有档位通用）

1. **禁止硬编码 RGB**：颜色一律走 `unbound_theme::Token` / 语义令牌，确保浅色、深色、高对比度三主题零适配成本。
2. **禁止裸拼设置页与分节标题**：设置页统一使用强类型 `SettingsPage` / `SettingsSection` / `SettingsCardGroup`（及 `SettingsCard` / `SettingsExpander`），非设置页分节统一使用 `ViewBuilder::section_stack`（`SectionStack` + 四档 `SectionDensity`），严禁在 `.gap(0.0)` 或等距 `col_stretch` 中混排裸标题与卡片。
3. **禁止裸拼浮层与野生 Z 序**：所有浮层与常驻悬浮面必须按 [overlays-and-floating-chrome.md](references/overlays-and-floating-chrome.md) 走标准通道、`ZBand`、`SurfaceChrome::overlay`（联动 `Token::SURFACE_TOP_HIGHLIGHT` 与 `OverlayElevationTier` 五档阴影）、`FloatingSurfaceDesc::compact_toolbar` 与三档 `OverlayPaddingPreset`，本仓零临时豁免（`LEGACY_EXEMPTIONS == {}`），严禁裸 `.portal_root()`、魔法 `.z_index()` 或手写 `OVERLAY_BG`。
4. **默认单色图标，内容优先**：工具栏、菜单、HUD 与常规列表行默认 T0 单色（或 T1 主题双色），把彩色留给真实媒体缩略图、T3 实体对象与 T4 顶层导航/品牌。
5. **溢出与持久化显式声明**：可滚动区域与可调尺寸浮层显式声明 `ScrollPersistence` / `UiStateScope`，避免无意图落盘或丢失用户状态。
6. **通知定性与单一反馈源红线**：严格按 [notifications-and-progress.md](references/notifications-and-progress.md) 四步定性选型；控件自身已呈现状态的常规成功操作零弹窗；单次动作最多触发 1 种通知通道并绑定 `dedup_key` 原地替换，由单一协调层统一派发，杜绝 `InfoBar` + `CompactPill` + `StandardCard` 多重弹窗与堆叠。
7. **禁止中途插入与布局扰动（Zero Layout Shift）**：工具栏固定前缀顺序与宽度永久锁定，上下文动态项一律尾部追加并优先溢出折叠；**动作按钮加载态** spinner 与文本间距保持 `6–8px` 且加载期间锁定按钮宽度，避免推挤兄弟控件；严禁在工作区内容上方流内插入条件横幅或筛选芯片条下推视口，详见 [density-and-layout.md](references/density-and-layout.md)。
8. **浮层视觉克制与 Accent 实心预算**：每张浮层/每区块最多 1 个 `Token::PRIMARY` 主 CTA（`StandardModal` 双区 `SURFACE_SUNKEN` 托盘内置多余主按钮自动降级）；多选/分段、工具栏开关与单选列表走柔底 + 指示条，禁止大药丸按钮进入桌面浮层（历史 `ButtonDesc::pill_filter` 已物理移除），暗色浮层统一走低饱和防透脏亚克力，详见 [overlays-and-floating-chrome.md](references/overlays-and-floating-chrome.md) 与 `<unbound-ui-root>/docs/adr/0127-dark-transient-acrylic-restrained-selection-and-layout-stability.md`。
9. **视觉克制与 Badge 去噪红线**：默认中性基底优先，静态属性走纯次级文本或微图标，严禁表格/状态栏/设置卡堆砌高饱和彩色大药丸或常驻不可消除角标；`InfoBadge` 仅限瞬态可消除提醒且同容器禁混用类型/尺寸，详见 [visual-restraint-and-badges.md](references/visual-restraint-and-badges.md)。
10. **耗时进度、实时速率与多阶段双层进度红线**：所有耗时操作（下载、扫描、导入导出、迁移、索引等）必须按 [notifications-and-progress.md](references/notifications-and-progress.md) 提供进度条 + 专属单位实时速率（`MB/s` / `文件/秒` / `条/秒`，250–500ms 平滑节流）+ ETA；多阶段任务采用「总体大进度条 + 当前阶段小进度条」双层结构；无法估算总量时展示不确定态动效 + 已处理计数 + 实时已耗时，杜绝静止假死态。
11. **设置侧栏扁平化与渐进钻入红线**：设置侧栏必须保持扁平无分组小标题（6–10 项舒适，`<= 12` 项硬上限）；新增设置优先归入现有顶级域，单页超密或重子模块（`>= 6` 项独立配置/独立表单列表）一律在右侧用钻入卡（`>`）下沉为二级子页并登记 `SettingsSearchIndex` `subpage_id` 直达，详见 `win11-settings-design`。
12. **交互复杂度硬预算与原生控件红线**：主命令栏顶层常驻 `<= 8` 项、右键菜单顶层 `<= 12` 项（严禁 30+ 项平铺）、快捷设置弹窗仅限高频即时项 `<= 8` 项；对比舞台模式切换收敛为单枚悬浮 `Segmented`；可写小文本默认走预览-编辑无缝融合态；明文禁止 `ButtonDesc::label("字段: 值")` 点击循环按钮与裸 ASCII 符号（`|<`、`<`、`>`）冒充图标，详见 [density-and-layout.md](references/density-and-layout.md)、[control-selection.md](references/control-selection.md) 与 [overlays-and-floating-chrome.md](references/overlays-and-floating-chrome.md)。
13. **全量多语种 i18n、A11y 标签本地化与零内部代号**：应用应预加载全量语种并支持「跟随系统 + 全部语种」下拉实时切换；窗口控制按钮（最小化/最大化/关闭）及核心视口控件的 A11y/ARIA 标签须同步接入 i18n；严禁向终端用户界面泄露内部代号或研发术语（如阶段代号 `R1/R2/R3/R5` 或内部渲染黑话 `LookDev`、`GTAO`、`AABB` 等）。
14. **单窗口首帧揭示僵尸守卫与 GPU 局部上传防崩溃基线**：单窗口 `DesktopApp` 启用 `deferred_show_on_first_frame` 时，僵尸退出检测必须守卫 `!(deferred_show_on_first_frame && !first_frame_presented)`，防止无托盘桌面应用在首帧呈现前静默退出；GPU 帧上传（`prepare_upload`）在局部上传路径必须统一校验包含 `Which::Primitives` 在内的全部缓冲池容量并在扩容时升级全量上传，同时确保跨页切换时的帧内缓冲生命周期安全，防止超出初始图元池容量或快速切页时在 Vulkan/Lavapipe 下触发 `SIGSEGV`。