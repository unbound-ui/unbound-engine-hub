# .pengj-templates/just/release.just — 统一云端发版入口（just 层托管，模板更新整页覆盖）
# 当前轨道：公开仓库 -> 自动路由至本仓手动发版工作流 release.yml。

# 触发云端正式发版（可选 VERSION 与 REF）
release VERSION="" REF="": (_release-dispatch VERSION REF "false" "false")

# 触发云端草稿发版供人工复核（可选 VERSION 与 REF）
release-draft VERSION="" REF="": (_release-dispatch VERSION REF "true" "false")

# 触发云端试运行发版（完整构建、打包与校验，不创建 Tag 或 Release）
release-dry VERSION="" REF="": (_release-dispatch VERSION REF "false" "true")


[private]
[windows]
_release-dispatch VERSION REF DRAFT DRY_RUN:
    @$ErrorActionPreference = 'Stop'; \
    if (-not (Get-Command gh -ErrorAction SilentlyContinue)) { Write-Error "触发云端发版需要安装 GitHub CLI（gh）。"; exit 1 }; \
    $ver = '{{VERSION}}'; \
    $ref = '{{REF}}'; \
    $draft = '{{DRAFT}}'; \
    $dryRun = '{{DRY_RUN}}'; \
    if ([string]::IsNullOrWhiteSpace($ver)) { $ver = 'auto' }; \
    $tag = if ($ver -ieq 'auto') { 'auto' } elseif ($ver.StartsWith('v')) { $ver } else { "v$ver" }; \
    $refLabel = if ([string]::IsNullOrWhiteSpace($ref)) { '<默认分支>' } else { $ref }; \
    Write-Host "正在触发本仓 release.yml（tag_name=$tag, target_ref=$refLabel, draft=$draft, dry_run=$dryRun）..."; \
    $ghArgs = @('workflow', 'run', 'release.yml', '-f', "tag_name=$tag"); \
    if (-not [string]::IsNullOrWhiteSpace($ref)) { $ghArgs += @('-f', "target_ref=$ref") }; \
    if ($draft -eq 'true') { $ghArgs += @('-f', 'draft=true') }; \
    if ($dryRun -eq 'true') { $ghArgs += @('-f', 'dry_run=true') }; \
    & gh @ghArgs; \
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

[private]
[unix]
_release-dispatch VERSION REF DRAFT DRY_RUN:
    @set -e; \
    command -v gh >/dev/null 2>&1 || { printf '%s\n' "错误：触发云端发版需要安装 GitHub CLI（gh）。" >&2; exit 1; }; \
    VER='{{VERSION}}'; \
    REF='{{REF}}'; \
    DRAFT='{{DRAFT}}'; \
    DRY_RUN='{{DRY_RUN}}'; \
    [ -n "$VER" ] || VER="auto"; \
    case "$VER" in auto|AUTO) TAG="auto" ;; v*) TAG="$VER" ;; *) TAG="v$VER" ;; esac; \
    printf '%s\n' "正在触发本仓 release.yml（tag_name=${TAG}, target_ref=${REF:-<默认分支>}, draft=${DRAFT}, dry_run=${DRY_RUN}）..."; \
    set -- workflow run release.yml -f "tag_name=$TAG"; \
    if [ -n "$REF" ]; then set -- "$@" -f "target_ref=$REF"; fi; \
    if [ "$DRAFT" = "true" ]; then set -- "$@" -f "draft=true"; fi; \
    if [ "$DRY_RUN" = "true" ]; then set -- "$@" -f "dry_run=true"; fi; \
    gh "$@"
