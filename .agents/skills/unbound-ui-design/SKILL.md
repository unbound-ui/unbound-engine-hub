---
name: unbound-ui-design
description: >-
  unbound-ui 框架耦合设计规范（自 ui-design L3-unbound-ui 独立拆出）：涵盖控件选型、三档密度与页面骨架、五类浮层通道、通知与进度反馈定性规范及视觉克制 / Badge 去噪红线。仅用于启用了 unbound-ui 模板层的项目。
---

# unbound-ui-design — `unbound-ui` 框架设计规范

本技能是从通用 `ui-design` 技能的 `L3-unbound-ui/` 独立拆出的框架专属设计参考真源，仅通过 `unbound-ui` 模板层注入，避免污染通用项目。

- 通用视觉与排版原则、Fluent 2 / WinUI 3 风格规律、Windows 11 设置页像素契约（L0–L2）仍保留在 `ui-design` 技能中。
- 涉及 `unbound-ui` 控件选型、三档密度、浮层通道、通知/进度反馈或 Badge 去噪时，先读 `unbound-ui-design-guide.md`，再按需读取 1–2 个 `references/*.md` 子分片。

## 文件索引

- `unbound-ui-design-guide.md`：总入口与按任务路由表
- `references/control-selection.md`：控件选型矩阵
- `references/density-and-layout.md`：三档密度与页面骨架
- `references/overlays-and-floating-chrome.md`：五类浮层通道与材质/Z 序
- `references/notifications-and-progress.md`：通知、Toast、InfoBar 与进度反馈定性规范
- `references/visual-restraint-and-badges.md`：视觉克制与 Badge 去噪红线