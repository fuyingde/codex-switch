# 构建与开发

Codex切号器的 Windows 原生实现。界面使用 Win32、Direct2D 和 DirectWrite，目标平台为 Windows 10/11 x64。

## 项目结构

| 路径 | 用途 |
| --- | --- |
| `src/` | 账号存储、额度查询、后台桥接、界面与在线更新实现 |
| `assets/` | 内嵌图标与图片资源，正式图标为 `app.ico` |
| `.cargo/config.toml` | Windows MSVC 静态运行库配置 |
| `Cargo.toml`、`Cargo.lock` | 项目配置与依赖锁文件 |
| `build.rs` | 图标与 EXE 版本资源构建 |
| `examples/` | 隔离测试使用的模拟后台及无界面测试程序 |
| `tests/` | 切号、连接、额度查询、更新及 DLL 依赖检查 |
| `package.ps1` | 构建并输出单文件 EXE |

## 构建

需要 Rust 的 `x86_64-pc-windows-msvc` 工具链、Visual Studio C++ 构建工具和 Windows SDK。在本目录执行：

```powershell
cargo build --release --locked
```

生成 `target/release/codex-switch.exe`。图标和版本信息内嵌在 EXE 中，用户无需额外安装界面或 MSVC 运行库。

将成品输出到仓库根目录并命名为 `Codex切号.exe`：

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File .\package.ps1
```

每次运行打包脚本默认先将补丁版本号加 1，并同步更新 `Cargo.toml` 和 `Cargo.lock`；需要指定正式版本时可传入 `-Version 0.5.26`。界面、EXE 版本资源和成品文件名使用同一版本。原文件被占用时另存成品，不结束正在运行的进程。

## 测试

测试需要 Python 3。首次取得 Cargo 依赖后，可离线执行：

```powershell
cargo test --offline --locked
cargo build --offline --locked --bin codex-switch --examples
python -B tests/test_seamless.py
python -B tests/test_launcher_lifetime.py
python -B tests/test_connection.py
python -B tests/test_readiness.py
python -B tests/test_runtime.py
python -B tests/test_startup.py
python -B tests/test_usage.py
python -B tests/test_update.py
```

测试使用虚构账号、隔离目录、本机 HTTP 服务和模拟子进程。界面测试使用实际绘制代码的离屏目标，覆盖大小面板、弹窗、不同 DPI、点击区域及吸顶状态；不运行真实账号操作。

可选导出界面预览：

```powershell
$env:CODEX_SWITCH_UI_RENDER_DIR = Join-Path (Get-Location) 'target\ui-preview'
cargo test --offline --locked
```

可选使用已安装的原版后台验证认证切换，仍使用虚构凭据和本机 HTTP 服务：

```powershell
python -B tests/test_seamless.py --real-cli "C:\path\to\original\codex.exe"
```

发布构建的 DLL 导入检查（不执行 EXE）：

```powershell
python -B tests/check_portable.py target/release/codex-switch.exe
```

## 后台桥接

自动发现桌面运行目录时，必须同时存在 `codex.exe`、`codex-code-mode-host.exe`、`codex-command-runner.exe` 和 `codex-windows-sandbox-setup.exe`，才参与按程序修改时间排序。目录名不作为版本号。安装桥接、代理启动与子后台启动都会校验运行目录；客户端更新后缓存路径失效时重新发现完整候选，找不到可用程序时报告原因并保留当前客户端与账号凭据。用户明确指定的独立 CLI 和隔离测试假程序不要求桌面辅助组件。

程序启动时检查后台连接。已就绪且协议兼容时复用现有桥接器；首次接入或确实缺失连接时自动接通，必要时重新打开 Codex。短暂状态超时不会触发客户端重启。

已登记且可响应但尚未就绪的后台视为仍在初始化，等待后仍未就绪则报告失败并保留当前客户端；仅明确协议不兼容时进入升级接通流程。界面自动接通只尝试一次，之后每 30 秒只读检查状态，连接迟到就绪时也会恢复顶部标记。手动切号结束后立即只读复核，不再因首次连接失败长期停留在「待就绪」。

大界面顶部连接状态区域可点击，未连接时主动尝试接通，已连接时重新检查并复用正常后台；连接期间禁止重复请求。若自动拉起失败，可以先手动打开 Codex，再点击这里重试，不需要重新启动切号器。每次手动尝试完成后仍回到只读健康检查，不循环重开客户端。

设置、确认、登录及更新弹窗使用约 160 毫秒的淡入淡出，关闭动画完成后才释放弹窗资源。确认切号后弹窗保持显示，按钮变为「正在切换」并禁止重复操作；排队时显示等待进度，后台验证切换成功后淡出，失败则在原弹窗保留错误并允许重试。

桥接程序保存在 `%LOCALAPPDATA%\CodexSwitch\bridge\`，通过 `CODEX_CLI_PATH` 接入原版后台，不修改 Codex 安装文件。连接就绪依据 `initialize` 成功响应。

启动配置输出、帮助、版本及后台子命令按一次性命令透传，保留原始输出、错误和退出码。默认 stdio、`--listen stdio://` 与 `--listen=stdio://` 共用无感桥接，其他传输方式由原版后台处理。

需要重新接通时，先在目标 Codex 目录执行启动配置检查（最多 30 秒、输出上限 1 MiB），检查失败保留当前客户端。接通失败恢复本轮修改前的启动设置和桥接配置；其他程序在此期间写入的新设置不覆盖。已就绪且协议兼容的连接继续复用，不重复执行启动检查。

正常切号通过原版后台认证接口执行，核对后台实际认证信息后提交本地凭据和账号列表。已有当前轮时排队，并暂缓新的 `turn/start`，待全部当前轮结束再切换。失败时回滚，正常切换保持客户端窗口和后台进程运行。添加账号可用默认浏览器或默认浏览器的私密窗口完成新账号登录；私密窗口支持 Edge、Chrome、Firefox、Brave、Opera、Vivaldi 和 Chromium。

切号期间的账号变化通知在后台认证验证和本地提交成功后才转发给客户端；失败回滚时丢弃目标账号的中间通知，通知客户端恢复后的账号状态。

控制接口只监听随机的 `127.0.0.1` 端口，并要求随机访问密钥。同一桥接进程的重复登记只计算一次。多个已就绪的后台同时使用同一 Codex 目录时，拒绝切换并显示代理、后台和宿主进程编号，便于排查；不会仅按窗口数量推断后台数量。

更新切号器仍复用已就绪且兼容的旧桥接器，不强制重启客户端；新桥接器的通知时序修正，在 Codex 下次正常启动并加载新版桥接器后生效。

## 常用命令

以下命令以构建产物为例，不带参数时打开图形界面：

```powershell
.\target\release\codex-switch.exe env
.\target\release\codex-switch.exe id
.\target\release\codex-switch.exe register
.\target\release\codex-switch.exe import "C:\path\to\auth.json"
.\target\release\codex-switch.exe list
.\target\release\codex-switch.exe usage
.\target\release\codex-switch.exe switch <ID或邮箱> --dry-run
.\target\release\codex-switch.exe switch <ID或邮箱>
.\target\release\codex-switch.exe seamless-status
.\target\release\codex-switch.exe cancel-switch
```

托盘右键菜单只提供「退出」。

## 存储与测试隔离

默认数据目录为 `%LOCALAPPDATA%\CodexSwitch\`，包含账号列表、凭据快照、界面设置、更新设置和桥接运行文件。

| 环境变量 | 用途 |
| --- | --- |
| `CODEX_HOME` | 当前 Codex 登录与配置目录 |
| `CODEX_SWITCH_DATA_HOME` | 切号器数据目录 |
| `CODEX_SWITCH_SETTINGS_FILE` | 用独立 JSON 文件替代用户环境设置，供隔离测试使用 |
| `CODEX_SWITCH_UI_FILE` | 界面设置文件 |
| `CODEX_SWITCH_DESKTOP_EXE` | 测试使用的桌面程序 |
| `CODEX_SWITCH_REAL_CLI` | 测试使用的后台程序 |

额度查询为各账号创建独立 profile 子进程，共用受控并发池，不修改全局环境或当前客户端。测试凭据必须为虚构数据。

## 兼容范围

- 无感切换针对已接入桥接器的本机 Desktop 后台；不切换云端任务、远程主机或其他独立 CLI 进程。
- 等待所有当前轮结束后切换；长期运行的任务会延长排队时间。队列保存在后台内存中。
- 浏览器登录和托管令牌刷新由原版 Codex 完成。
- 后台认证接口仍可能随 Codex 更新变化；接口不兼容时停止切换并报告错误。
