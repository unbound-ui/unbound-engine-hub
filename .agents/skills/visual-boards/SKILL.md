---
name: visual-boards
description: >-
  通用实况视觉画廊技能（支持单板与总览目录+多模块画廊双模式、任意 N 平台自适应排版），以 `.github/visual-manifest.toml` v2 为配置真源。定义媒介选型（WebP / 高压缩 H.264 MP4）、自适应排版规范（1 平台单图、2–3 平台并排对比表、4+ 平台与短视频纵向堆叠）、隐藏锚点幂等自发现建单、主干实况如实覆盖与异常原地告警、总览异常计数汇总、视觉回归追踪同步，以及 `scripts/sync-visual-board.mjs` 确定性原地同步流程。
  Triggers: /visual-boards, visual-boards, 视觉画廊, 视觉状态刷新, 刷新画廊, 更新视觉基线.
---

<!-- PENGJ_TEMPLATE_START -->
# visual-boards —— 通用实况视觉画廊与同步规范（v2）

本技能是以 `.github/visual-manifest.toml` v2 为真源的**通用实况视觉画廊展示与同步规范**。常驻模块画廊与总览目录默认承载于 **GitHub Discussions**（彻底与 Issues 列表隔离，零常驻 Open Issue 噪音）；主干 CI 采集真实构建产物后如实覆盖上墙，使渲染退化与卡加载异常第一时间可见，不再被旧健康图遮蔽。

## 1. 与其他技能的职责边界

| 技能 | 唯一职责 | 不做什么 |
| :--- | :--- | :--- |
| `qa-accept` | PR / 功能级热机验收、L1–L4 巡检与缺陷分流 | 不阻塞主干实况画廊刷新 |
| `pr` | 在 PR 正文或评论放 1–3 个精选省流量 `user-attachments` 视觉证据以过 `gate.yml` | 不维护主干常驻画廊 |
| `go` | 端到端编排；委派视觉画廊刷新与收口简报 | 不再手写 `<details>` 折叠块编辑 `[Visual Status]` |
| **`visual-boards`（本技能）** | 规定媒介红线、任意 N 平台自适应排版、隐藏锚点幂等建单、实况如实覆盖、异常原地告警、总览异常汇总与回归追踪同步 | 不写工程流水账、不刷画廊评论区、不用旧健康图掩盖坏图 |

## 2. 展示维度与任意 N 平台自适应排版

### 2.1 媒介选型与省流量硬规格

| 媒介类型 | 适用场景 | 省流量格式与体积红线 |
| :--- | :--- | :--- |
| **静态图（WebP，禁直传 PNG）** | 静态布局、对齐、间距、图标清晰度、文案排版、弹窗/空态/报错态 | 统一 **`.webp`（`q=82–85`）**，单张目标 `< 300 KB`、硬上限 `1 MiB`；`--check-file` 硬拦截 PNG |
| **短视频（高压缩 H.264 MP4，禁 WebM/GIF）** | 连续动态交互或多模态实证：拖拽预览与落盘、滚动/缩放流畅度、动效过渡、UI 点击播放联动的带声实况录屏 | **`libx264` + `yuv420p` + `CRF 28` + `15–20fps` + `-movflags +faststart`**（无声加 `-an`；`flows` 声明 `audio = true` 时保留 **`aac` 音轨**并校验非静音），`<= 20s`、目标无声 `< 1.5 MiB` / 带声 `< 2 MiB`、硬上限 `4 MiB`；裸链独占一行（严禁进 Markdown 表格）；`--check-file` 硬拦截 WebM 与 GIF（传 `--require-audio` 时硬校验音轨存在与非静音） |

### 2.2 自适应多平台排版规则

目标平台由 `.github/visual-manifest.toml` 的 `platforms = [...]` 显式声明（不写死双平台）：

1. **1 平台静态图（WebP）**：直接单图展示（`![名称（平台）](url)`），不留空列。
2. **2–3 平台静态图（WebP）**：自动渲染 2–3 列并排对比表（`| P1 | P2 |` 或 `| P1 | P2 | P3 |`）。
3. **4+ 平台静态图（WebP）**：按平台纵向堆叠展示，每张图上方标注平台名。
4. **短视频（H.264 MP4）**：**严禁放进 Markdown 表格**，一律按平台纵向堆叠裸链接。
5. **双主题（浅色 / 深色）实况对照**：凡支持浅色与深色双主题（含跟随系统主题）的应用，**必须**在 `.github/visual-manifest.toml` 声明 `themes = ["light", "dark"]` 并为各核心页面同时产出 `<surface>_light.webp` 与 `<surface>_dark.webp`（或 `<surface>_<state>_light.webp` / `<surface>_<state>_dark.webp`）。单平台画廊下，`sync-visual-board.mjs` 会自动将同页浅/深图合并为 2 列并排对比表（`| 浅色（Light） | 深色（Dark） |`）；多平台画廊下会自动将同页浅色多平台表与深色多平台表紧邻成对展示，杜绝深色模式对比度与细线退化盲区。

## 3. 实况模式、异常原地告警与回归追踪

- **主干实况模式（默认）**：`sync-visual-board.mjs` 默认允许实况覆盖上墙，**不再强制 `--qa-checked` 阻断**；异常画面如实上墙，避免盲区。
- **PR 级 `--qa-checked`（可选 / 向后兼容）**：保留用于 PR 验收或人工核验显式确认。
- **单条目异常原地告警**：传入 `--status anomaly --anomaly-reason "<原因>"` 时，在该条目前原地标注醒目告警与确定性隐藏标记 `<!-- visual-anomaly: <item_key> | <原因> -->`；后续以 `--status ok` 重采覆盖时自动清除告警标记。
- **总览目录异常计数汇总（`--sync-hub`）**：原地刷新无图总览目录 Discussion（`<!-- visual-hub -->`），使用完整 Discussion URL（`https://github.com/<owner>/<repo>/discussions/<编号>`）并汇总各模块异常数。
- **事件驱动「视觉回归追踪 Issue」（`--sync-regression-issue`）**：通过隐藏锚点 `<!-- visual-regression-tracker -->` 幂等管理仓库唯一 `[Visual Regression]` Issue——**仅当活跃异常数 > 0 时新建或自动 Reopen，异常清零时自动关闭（`completed`）**，不在干净仓库里留下空壳 Open Issue。
- **活看板与阶段快照分离**：`[[visual_boards]]` 仅登记固定模块活看板（原地覆盖更新）；一次性 Epoch/Milestone 交付验收快照沉淀到 PR 评论、Release Notes 或已关闭归档，严禁长期挂在 Open Issues。

## 4. 纯展示与更新铁律

1. **正文纯展示、零工程噪声**：严禁日期（`YYYY-MM-DD`）、PR/Spec 编号、Commit SHA、`Lavapipe`/`Xvfb`/`Win2025` 或顶部免责横幅。
2. **每图/每视频必带一句人话说明**：格式固定为 `**画面名称**：一句话说明界面看点`。
3. **全展开、零折叠、不刷评论**：严禁 `<details>` 折叠；仅原地编辑正文，不刷更新日志评论。
4. **总览目录纯净性**：总览目录 Issue 严禁放图片或视频。

## 5. 清单 v2 与隐藏锚点自发现

- **三级声明结构**：`platforms` → `[[visual_boards]]`（可选 `watch_paths` 与可选 `discussion_number`）→ `[[surfaces]]` → `states`（WebP）/ `flows`（H.264 MP4）。
- **GitHub Discussions 默认载体与隐藏锚点自发现**：`[visual_status].carrier` 默认为 `"discussion"`（优先匹配 `discussion_category = "Visual Boards"`，自动降级至 `"Show and tell"` / `"General"`，未开启 Discussions 时自动启用）。脚本通过正文顶部 `<!-- visual-board-id: <board_id> -->` 与 `<!-- visual-hub -->` 幂等发现既有 Discussion；不存在时自动新建，**绝不反向提交修改仓库文件**。仅在显式传 `--carrier issue` 或 `--issue <编号>` 时兼容旧 Issue 模式。
- **存量一键迁移**：执行 `--migrate-issues-to-discussions` 可把仓库内残留的 Open `visual-board` Issue 幂等迁入 Discussions、重写总览链接、关闭旧 Issue，并同步/自动关闭零异常 `[Visual Regression]`。

## 6. 确定性原地同步脚本（`scripts/sync-visual-board.mjs`）

脚本源码保持 **100% 纯英文/ASCII**（满足双向 `i18n_audit` 门禁）。

```bash
# 1. 上传前本地预检（硬拦截 PNG/WebM/GIF/空文件/超限文件；带声流追加 --require-audio）
node .agents/skills/visual-boards/scripts/sync-visual-board.mjs \
  --check-file out.webp --check-file out.mp4
node .agents/skills/visual-boards/scripts/sync-visual-board.mjs \
  --check-file playback-with-audio.mp4 --require-audio --min-audio-db -50

# 2. 实况多平台整块更新（自适应 1 / 2-3 / 4+ 排版，无需 --qa-checked）
node .agents/skills/visual-boards/scripts/sync-visual-board.mjs \
  --board core-workspace \
  --live \
  --platforms "Windows,Linux,macOS" \
  --scene main-overview \
  --title "主界面总览" \
  --image-multi "默认启动视图|默认启动主界面布局。|https://github.com/user-attachments/assets/<u1>|https://github.com/user-attachments/assets/<u2>|https://github.com/user-attachments/assets/<u3>"

# 3. 单点异常原地告警 + 刷新总览异常计数 + 更新唯一视觉回归追踪 Issue
node .agents/skills/visual-boards/scripts/sync-visual-board.mjs \
  --board core-workspace \
  --status anomaly \
  --anomaly-reason "对比页卡在加载占位文案" \
  --replace-image "默认启动视图||https://github.com/user-attachments/assets/<broken-uuid>" \
  --sync-hub \
  --sync-regression-issue

# 4. 存量 Open 视觉看板 Issue 一键迁移至 GitHub Discussions（自动关闭旧看板单与 0 异常回归单）
node .agents/skills/visual-boards/scripts/sync-visual-board.mjs \
  --migrate-issues-to-discussions

# 5. 向后兼容：PR 验收显式 --qa-checked 原地换图
node .agents/skills/visual-boards/scripts/sync-visual-board.mjs \
  --board core-workspace \
  --qa-checked \
  --replace-image-pair "左右分屏||https://github.com/user-attachments/assets/<left-uuid>|https://github.com/user-attachments/assets/<right-uuid>"
```

- 可先追加 `--dry-run` 本地预览变更，不实际编辑 GitHub Discussions 或 Issue。
<!-- PENGJ_TEMPLATE_END -->

<!-- 以下为项目专属区域（模板更新时完整保留；画廊映射真源仍为 .github/visual-manifest.toml）。 -->
