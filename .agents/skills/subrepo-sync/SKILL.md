---
name: subrepo-sync
description: >-

  通用的子仓库与子模块依赖同步、确定性迁移账本消费、变动语义聚类分析与宿主适配技能。升级指针后优先联动 dependency-migrate 消费上游 docs/migrations/*.md 分片迁移账本并推进 .pengj-templates/migrations.toml 水位线，无账本时回落按约定式提交与领域子系统聚类分析影响面、指导宿主代码重构与门禁核验。当需要升级 Git Submodule、CMake FetchContent 或独立子仓库依赖、同步子模块最新提交、排查子仓库变动影响面或适配新特性时使用。 Triggers: subrepo-sync, submodule-sync, subrepo, submodule, update-subrepo, upgrade-subrepo, sync-submodule.

---

<!-- PENGJ_TEMPLATE_START -->

# 子仓库同步与升级 (Subrepo Sync)

用于在宿主项目中受控升级外部依赖子仓库（Git Submodule、CMake FetchContent、独立子仓库等），升级指针后优先联动 `dependency-migrate` 确定性消费上游分片迁移账本（`docs/migrations/*.md`）并推进 `.pengj-templates/migrations.toml` 水位线，无账本时回落按子系统聚类分析未应用提交、指导业务组件重构与门禁回归。

## 快速开始

只要仓库存在 `.pengj-templates/migrations.toml`，优先使用零依赖跨平台迁移账本脚本；仅当旧上游尚未建立 `docs/migrations/` 账本时，回落使用 PowerShell 提交聚类脚本：

```bash
# 1. 跨平台提取全部已登记上游的待消费迁移账本条目
node .agents/skills/dependency-migrate/scripts/migration-ledger.mjs pending

# 2. 精确提取指定上游在 (old_ref, new_ref] 区间内的 docs/migrations/*.md
node .agents/skills/dependency-migrate/scripts/migration-ledger.mjs diff \
  --upstream <name> --from <old_ref> --to <new_ref>
```

```powershell
# 兜底（无 docs/migrations/ 的旧上游）：PowerShell 按提交标题聚类分析影响面
pwsh .agents/skills/subrepo-sync/scripts/show-unapplied-commits.ps1 -SubrepoPath "<子仓库路径>"
pwsh .agents/skills/subrepo-sync/scripts/show-unapplied-commits.ps1 -SubrepoPath "<子仓库路径>" -Update
```

## 登记表是唯一事实源

**先读 `.pengj-templates/subrepo.toml` 与 `.pengj-templates/migrations.toml`。** `.pengj-templates/subrepo.toml` 是本项目全部外部子仓库的机器可读登记表：每个子仓库一张 `[[subrepo]]` 表，记着名称、相对路径、依赖模式、上游跟踪分支，以及该子仓库是否自带工作区定义。`.pengj-templates/migrations.toml` 负责追踪 `submodule`、`cargo-git` 与 `release-pin` 三类上游的迁移水位线（`last_migrated_ref`、`applied_ids`、`dismissed_ids`）。

```toml
[[subrepo]]
name = "example-subrepo"
path = "submodules/example-subrepo"
mode = "submodule"        # submodule | fetch | local
upstream = "origin/main"
has_workspace = false
expose_skills = ["example-skill"]   # 可选：由 `doctor --fix` 投影到根仓 .agents/skills/
```

由此有两条规矩：

- **登记表决定有哪些子仓库。** 不要依据手工维护的 Markdown 表格行事：那张表无法被程序解析，
  技能与体检命令会对「本项目依赖哪些子仓库」产生分歧。体检命令
  （`pengj-templates-cli subrepo check`）读的就是这份文件，因此技能建议升级的对象
  与体检检查的对象永远是同一批。
- **依赖模式决定该做什么。** `submodule` 要查指针与就绪状态；`fetch` 的版本锁在宿主构建系统里；
  `local` 是本机的同级目录。模式是封闭枚举，写出三种之外的值是硬错误，绝不静默跳过。

用下面这条命令把登记表渲染成人类可读的清单：

```powershell
pengj-templates-cli subrepo list --dir .
```

## 标准升级工作流

```
[0. 读取登记表与水位线] ──► [1. 识别基线与目标] ──► [2. 安全签出与指针更新] ──► [3. 迁移账本消费 (dependency-migrate) / 提交聚类兜底] ──► [4. 宿主适配与水位线推进] ──► [5. 门禁验证与提交]
```

### 步骤 0：0-API 新鲜度短路检查（启动时与开 PR 前强制执行）
在同步、编译或创建 PR 之前，先对宿主默认分支执行确定性 **0-API 新鲜度短路检查**，避免并发级联场景下重复构建或提交已被覆盖的冗余 PR：

```bash
git fetch origin <default_branch>
ORIGIN_SUBMOD_SHA=$(git rev-parse "origin/<default_branch>:<子仓库路径>")
if git -C <子仓库路径> merge-base --is-ancestor <target_sha> "$ORIGIN_SUBMOD_SHA"; then
  echo "目标提交已被 origin/<default_branch> ($ORIGIN_SUBMOD_SHA) 包含或超越，立即短路停步。"
  exit 0
fi
```

只要 `<target_sha>` 已经是 `<origin_default_submod_sha>` 的祖先，立即停止并汇报“目标提交已被默认分支包含/超越”。在推送或打开 PR 前须再复核一次该 0-API 检查。

### 步骤 1：识别基线与目标
1. 读取当前子仓库锁定指针：`git -C <子仓库路径> rev-parse HEAD`。
2. 探测目标更新源：
   - 本地同级联调目录（`..\<subrepo>`）；
   - 环境变量指定目录（`$env:<NAME>_DIR`）；
   - 远程主干分支（`origin/main` 或 `origin/master`）。
3. **多个待合入提交各自 bump 过指针时，先判先后再定目标**：新指针必须是旧指针的**后代**才安全，
   否则合入的功能会**静默失效**（QML/接口层面表现为属性或符号不存在）。
   取各提交里的指针值（`git show <sha>:<锁文件> | grep <PIN 变量>`），在子仓库内
   `git fetch origin <sha>` 之后（本地常缺该对象，**必须先 fetch**）用
   `git merge-base --is-ancestor <旧> <新>` 判定；最后再对照实际构建用的源码目录确认目标能力确实存在。

### 步骤 2：安全签出与指针更新
- 确认子仓库与宿主工作区干净无脏改动（`git status --short`）；
- 签出目标提交（`git checkout <新Commit>` 或执行项目专用更新命令）。

### 步骤 3：确定性迁移账本消费（首选）与提交聚类（兜底）
1. **首选（联动 `dependency-migrate`）**：只要 `.pengj-templates/migrations.toml` 已登记该上游（或上游维护了 `docs/migrations/`），立即运行 `node .agents/skills/dependency-migrate/scripts/migration-ledger.mjs pending`（或 `diff --upstream <name> --from <old> --to <new>`），严格按 `dependency-migrate` 技能逐条消化 `breaking`、`new-system` 与 `deprecation` 迁移条目。
2. **兜底（语义提交聚类）**：仅当上游尚未提供 `docs/migrations/` 账本时，提取区间提交（`git log <旧Commit>..<新Commit> --oneline --no-merges`）并按子系统聚类：
   - **💥 破坏性变动 (Breaking Changes)**：`feat!:`, `fix!:`, `BREAKING CHANGE:` ➔ 重点研判 API 破坏与类型变动；
   - **🎬 动效与过渡 (Motion)**：`motion`, `easing`, `animate` ➔ 检查退出动画、缓动曲线与时钟坍缩契约；
   - **🎨 设计令牌与色彩 (Tokens & Themes)**：`token`, `theme`, `palette` ➔ 遵循背景/前景色成对自洽律；
   - **📐 样式与层叠 (Styles & Layers)**：`styles`, `cascade-layer`, `css` ➔ 确保样式层叠优先级不被覆盖；
   - **🧩 规范组件与接口 (Components)**：`component`, `feat(...)` ➔ 遵循组件自举律，替换业务自研轮子；
   - **⚡ 性能与 🐛 缺陷修复 (Perf & Fixes)**：`perf:`, `fix:` ➔ 清理宿主内临时规避代码。

### 步骤 4：宿主代码适配、重构与推进水位线
1. 检索宿主项目中是否有对应功能的自研手写实现，将其重构替换为规范组件，并完成 `dependency-migrate` 列出的全部适配项；
2. 严格遵循宿主架构红线（见托管块外的项目专属区）；
3. 适配与自检通过后，原子推进 `.pengj-templates/migrations.toml` 水位线：

```bash
node .agents/skills/dependency-migrate/scripts/migration-ledger.mjs mark-applied \
  --upstream <name> --ref <new_ref> --apply <id1,id2> [--dismiss <id3>]
```

随后运行 `node .agents/skills/dependency-migrate/scripts/migration-ledger.mjs pending --fail-on-pending` 确认无遗留水位线漂移。

### ⚠️ 升级后先重建测试目标（陈旧产物陷阱）

常规构建命令通常**只产出主程序，不产出测试可执行文件**；而依赖模块（静态库、资源、QML 等）
是编译进各个测试可执行文件的。升级依赖指针后若直接跑测试门禁，**旧可执行文件会用旧依赖模块去加载
新源码树里的资源**，报出一串看似自伤的错：

- `Cannot assign to non-existent property "<新增属性>"`；
- `Type <宿主组件> unavailable`；
- 若同时并行改过宿主自身的代码，还会冒出毫不相关的同类报错（同因：可执行文件早于该属性入库）。

**这些是陈旧产物的假阳性，不是回归**——先重建（重链）测试目标即可消除。
动手排查前，先确认测试可执行文件的构建时间是否晚于本次依赖更新。

### 步骤 5：门禁验证与规范提交
1. 执行宿主技术栈的编译、类型检查与单元测试；
2. 若该条目声明了 `expose_skills`，运行 `just doctor --fix` 刷新或自愈根仓 `.agents/skills/` 投影链接；
3. 运行项目专属的卫生门禁、迁移水位线校验（`pengj-templates-cli migration check` / `gate check-migration`）与界面真实环境核验；
4. **推前子模块指针与新鲜度双检**：提交并推送下游集成 PR 前，执行 `git fetch origin <default_branch>` 并同时检查：① 步骤 0 的 0-API 新鲜度短路（`git merge-base --is-ancestor <target_sha> <origin_default_submod_sha>`，若已被包含/超越则直接收口不开冗余 PR）；② 下游 `origin/<default_branch>:<子仓库路径>` 的子模块指针是否已领先本地基线指针（`git rev-parse <base_ref>:<子仓库路径>`）——若已领先，先将本地分支变基对齐至 `origin/<default_branch>` 再提交与推送，避免合入窗口反复 rebase。对齐后再撰写规范提交信息（含已更新的 `.pengj-templates/migrations.toml`，如 `chore(deps): 更新 <subrepo> 至 <hash> 并适配组件规范`）并立即 push。

## 详细指南与实战案例（渐进式披露）

- [子仓库系统架构与依赖模式详解](REFERENCE.md)
- [历史真实升级与组件重构案例](EXAMPLES.md)

<!-- PENGJ_TEMPLATE_END -->


<!-- 以下为项目专属区域：模板更新只替换上方托管块，本区域归项目所有、完整保留。 -->
## 项目专属子仓库配置与门禁契约

> 在此处声明领域专属聚类关键词、宿主验证门禁与架构红线。

### 1. 子仓库登记（可选展示）

权威登记在 `.pengj-templates/subrepo.toml` —— 读它，并且增删子仓库、改指向时同步维护它。
下表是**由登记表派生的可选人类可读快照**，不是事实源，也没有任何工具会解析它。
若它与登记表不一致，以登记表为准。

| 子仓库名称 | 相对路径 | 依赖模式 (Submodule / FetchContent / 本地) | 上游跟踪分支 |
| :--- | :--- | :--- | :--- |
| `example-subrepo` | `submodules/example-subrepo` | Git Submodule | `origin/main` |

### 2. 宿主架构红线
- **单真相源驱动**：严禁在依赖缓存目录中直接修改或分叉；所有通用组件与契约必须源自 upstream。
- **组件自举律**：上游一旦推出规范控件，必须及时重构并移除宿主自研的重复手写实现。

### 3. 项目专属验证门禁
```powershell
# 静态与编译检查
# cargo check --workspace
# pnpm build

# 自动化测试与卫生门禁
# cargo nextest run --workspace
# pwsh tools/hygiene.ps1
```
