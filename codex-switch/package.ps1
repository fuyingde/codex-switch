# 把 release 构建打包成项目根目录下的 `Codex 切号.exe`
# 用法（在 codex-switch 目录下）：
#   powershell -ExecutionPolicy Bypass -File .\package.ps1

param(
    [ValidatePattern('^[0-9]+\.[0-9]+\.[0-9]+$')]
    [string]$Version
)

$ErrorActionPreference = 'Stop'

$codexSwitchProjectRoot = Split-Path -Parent $PSScriptRoot
$codexSwitchCargoPath = Join-Path $PSScriptRoot 'Cargo.toml'
$codexSwitchLockPath = Join-Path $PSScriptRoot 'Cargo.lock'
$codexSwitchCargo = Get-Content -LiteralPath $codexSwitchCargoPath -Raw -Encoding UTF8
$codexSwitchLock = Get-Content -LiteralPath $codexSwitchLockPath -Raw -Encoding UTF8
if ($codexSwitchCargo -notmatch '(?m)^version\s*=\s*"([0-9]+\.[0-9]+\.[0-9]+)"') {
    throw '无法读取 Cargo.toml 中的 package.version'
}
$codexSwitchPreviousVersion = $Matches[1]
$codexSwitchVersionParts = $codexSwitchPreviousVersion.Split('.')
$codexSwitchVersion = if ($Version) { $Version } else { '{0}.{1}.{2}' -f $codexSwitchVersionParts[0], $codexSwitchVersionParts[1], ([int]$codexSwitchVersionParts[2] + 1) }
$codexSwitchPackageVersionPattern = [regex]::new('(?m)^(version\s*=\s*")[0-9]+\.[0-9]+\.[0-9]+(\")')
$codexSwitchLockVersionPattern = [regex]::new('(?m)(^name = "codex-switch"\r?\nversion = ")[^"]+("\r?$)')
$codexSwitchLockMatch = $codexSwitchLockVersionPattern.Match($codexSwitchLock)
if (-not $codexSwitchLockMatch.Success -or $codexSwitchLockMatch.Value -notmatch ('version = "' + [regex]::Escape($codexSwitchPreviousVersion) + '"')) {
    throw 'Cargo.toml 与 Cargo.lock 的程序版本不一致，未修改版本号'
}
$codexSwitchVersionReplacement = '${1}' + $codexSwitchVersion + '${2}'
$codexSwitchNextCargo = $codexSwitchPackageVersionPattern.Replace($codexSwitchCargo, $codexSwitchVersionReplacement, 1)
$codexSwitchNextLock = $codexSwitchLockVersionPattern.Replace($codexSwitchLock, $codexSwitchVersionReplacement, 1)
$codexSwitchUtf8 = [System.Text.UTF8Encoding]::new($false)
try {
    [System.IO.File]::WriteAllText($codexSwitchCargoPath, $codexSwitchNextCargo, $codexSwitchUtf8)
    [System.IO.File]::WriteAllText($codexSwitchLockPath, $codexSwitchNextLock, $codexSwitchUtf8)
} catch {
    [System.IO.File]::WriteAllText($codexSwitchCargoPath, $codexSwitchCargo, $codexSwitchUtf8)
    [System.IO.File]::WriteAllText($codexSwitchLockPath, $codexSwitchLock, $codexSwitchUtf8)
    throw
}
Write-Output ("打包版本：{0} -> {1}" -f $codexSwitchPreviousVersion, $codexSwitchVersion)
$codexSwitchPackagePath = Join-Path $codexSwitchProjectRoot ("Codex切号-{0}.exe" -f $codexSwitchVersion)
$codexSwitchTargetRoot = if ([string]::IsNullOrWhiteSpace($env:CARGO_TARGET_DIR)) {
    Join-Path $PSScriptRoot 'target'
} else {
    [System.IO.Path]::GetFullPath($env:CARGO_TARGET_DIR)
}

Push-Location $PSScriptRoot
try {
    cargo build --release --offline --locked
    if ($LASTEXITCODE -ne 0) { throw "构建失败，退出码：$LASTEXITCODE" }
    $codexSwitchBuiltPath = Join-Path $codexSwitchTargetRoot 'release\codex-switch.exe'
    if (-not (Test-Path -LiteralPath $codexSwitchBuiltPath)) { throw "构建产物不存在：$codexSwitchBuiltPath" }
    # Stage beside the built EXE, then move on the same volume. This preserves the
    # build's integrity label instead of inheriting a Low label from a sandboxed
    # project root. No administrator rights or directory permission changes needed.
    $codexSwitchStagePath = Join-Path (Split-Path -Parent $codexSwitchBuiltPath) ('package-' + [guid]::NewGuid().ToString('N') + '.exe')
    try {
        Copy-Item -LiteralPath $codexSwitchBuiltPath -Destination $codexSwitchStagePath
        try {
            Move-Item -LiteralPath $codexSwitchStagePath -Destination $codexSwitchPackagePath -Force
        } catch {
            if (-not (Test-Path -LiteralPath $codexSwitchPackagePath)) { throw }
            # Never stop a running switcher or Codex just to replace a locked EXE.
            $codexSwitchVersion = (Get-Item -LiteralPath $codexSwitchBuiltPath).VersionInfo.FileVersion
            $codexSwitchPackagePath = Join-Path $codexSwitchProjectRoot ('Codex切号-' + $codexSwitchVersion + '.exe')
            if (Test-Path -LiteralPath $codexSwitchPackagePath) {
                $codexSwitchPackagePath = Join-Path $codexSwitchProjectRoot ('Codex切号-' + $codexSwitchVersion + '-' + (Get-Date -Format 'yyyyMMdd-HHmmss-fff') + '.exe')
            }
            Move-Item -LiteralPath $codexSwitchStagePath -Destination $codexSwitchPackagePath
            Write-Warning '原 EXE 无法覆盖，已另存新版；请自行退出旧版后再测试。'
        }
    } finally {
        if (Test-Path -LiteralPath $codexSwitchStagePath) { Remove-Item -LiteralPath $codexSwitchStagePath }
    }
}
catch {
    # No package was delivered: restore both version files for a clean retry.
    [System.IO.File]::WriteAllText($codexSwitchCargoPath, $codexSwitchCargo, $codexSwitchUtf8)
    [System.IO.File]::WriteAllText($codexSwitchLockPath, $codexSwitchLock, $codexSwitchUtf8)
    throw
}
finally {
    Pop-Location
}

$codexSwitchPackageFile = Get-Item -LiteralPath $codexSwitchPackagePath
"已输出：{0}" -f $codexSwitchPackageFile.FullName
"体积：{0} MB" -f [math]::Round($codexSwitchPackageFile.Length / 1MB, 2)
