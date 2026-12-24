---
name: unbound-ui-design
description: >-
  unbound-ui 框架耦合设计规范（自 ui-design L3-unbound-ui 独立拆出）：涵盖控件选型、三档密度与页面骨架、五类浮层通道、通知与进度反馈定性规范、视觉克制 / Badge 去噪红线，以及严禁未经授权私自自定义样式的治理契约。仅用于启用了 unbound-ui 模板层的项目。
  Triggers: /unbound-ui-design, unbound-ui-design, unbound 控件选型, 密度档位, 浮层通道, Badge 去噪.
---

# unbound-ui-design — `unbound-ui` 框架设计规范

本技能是从通用 `ui-design` 技能的 `L3-unbound-ui/` 独立拆出的框架专属设计参考真源，仅通过 `unbound-ui` 模板层注入，避免污染通用项目。

- 通用视觉与排版原则、Fluent 2 / WinUI 3 风格规律、Windows 11 设置页像素契约（L0–L2）仍保留在 `ui-design` 技能中。
- 涉及 `unbound-ui` 控件选型、三档密度、浮层通道、通知/进度反馈或 Badge 去噪时，先读 `unbound-ui-design-guide.md`，再按需读取 1–2 个 `references/*.md` 子分片。

## 治理红线与协同入口

1. **严禁未经授权的私自自定义样式**：实现业务界面时必须优先消费 `unbound-ui` 标准控件与语义 Token。**严禁**在未获人工明确授权（`ui-refactor` 三态账本 `🔴` 批复）的情况下，绕过标准控件手绘野生低层节点样式或强行魔改框架风格；若在全自动 `/go` 模式下遇到超出框架能力的理想设计，一律降级为现有标准控件落地，并开立异步 `ui-gap`（`ready-for-human`）Issue 附对比图供人工事后拍板。
2. **成体系重构**：大型或单页 UI 重构联动 **`ui-refactor`**（净室原型 + `Feasibility Mapper` 三态门禁 + 实机对比 QA）。
3. **自我迭代**：**严禁就地修改下游仓 `.agents/skills/unbound-ui-design/`**；发现框架级设计盲区或高频坑点时，派发独立全新上下文子代理执行 **`ui-skill-evolver`** 回写顶层模板仓真源并热同步。

## 文件索引

- `unbound-ui-design-guide.md`：总入口与按任务路由表
- `references/control-selection.md`：控件选型矩阵
- `references/density-and-layout.md`：三档密度与页面骨架
- `references/overlays-and-floating-chrome.md`：五类浮层通道与材质/Z 序
- `references/notifications-and-progress.md`：通知、Toast、InfoBar 与进度反馈定性规范
- `references/visual-restraint-and-badges.md`：视觉克制与 Badge 去噪红线