# GPT 白龙娘桌宠 (GPT White Dragon Desktop Pet)

基于 **Tauri v2 (Rust + TypeScript + HTML5 2x Canvas)** 构建的轻量跨平台二次元「GPT 白龙娘」AI 桌面宠物。


[Download for Windows and macOS](https://github.com/Mao-maocoder/GPT_pet/releases/latest) · [English guide and translation template](LANGUAGES.md)

右键龙娘打开快捷菜单，鼠标移开后菜单会自动收起。短暂移出再移回不会关闭。语言和 Codex 设置面板可用「返回」退出。

从 v0.1.4 起，同一系统用户重复启动桌宠时只保留第一个实例。更新前请从托盘或菜单栏退出所有旧版。若本机联动端口 17340 正被占用，桌宠会在端口释放后自动恢复监听。

## 界面语言

桌宠默认跟随系统首选语言，支持简体中文、繁體中文、English、日本語、한국어、Español、Français、Deutsch、Português (Brasil) 和 Русский。没有匹配的语言时使用英文。右键龙娘，点击带地球图标的「语言」即可切换，重启后保留选择。

想增加自己的语言，可以复制 [英文模板](src/locales/en.json)，修改 `locale`、`name` 和翻译文字，保留花括号里的占位符，再从「语言 → 导入语言包」选取 UTF-8 JSON 文件。最多 128 KiB，未翻译的词条可以删掉，会自动使用英文。一次保存一个自定义语言包，导入新包会替换旧包。文件仅在本机读取，外部脚本发送的自定义台词保留原文。

## 在 Mac 上运行

Mac 版面向 macOS 12 及以上，使用同一个 Universal 安装包兼容 Apple Silicon 和 Intel。

1. 打开构建生成的 `WhiteDragonPet-macOS-universal.dmg`，把 `GPT Dragon Pet.app` 拖到「应用程序」后启动。菜单栏图标可用于唤回、重置位置和退出，默认不在 Dock 中显示。
2. 右键或按住 Control 点龙娘打开菜单。长按可拎起，拖到另一个显示器后松开。漫游和重置按当前屏幕的可用区域定位。
3. 要试窗口落座，把普通窗口往下拖，让顶边距离菜单栏至少 280 点，并留出足够宽度。落座时仅使用 [Core Graphics 窗口信息](https://developer.apple.com/documentation/coregraphics/cgwindowlistcopywindowinfo(_:_:)) 中的几何和数字字段，不截屏、不读取窗口标题。目标被遮挡或最小化时龙娘会飞回。

## Windows 和 macOS 上的 Codex 联动

当 5 小时或本周额度用完时，龙娘会消散。可以在托盘或菜单栏提前唤回，额度恢复后她会变回实体。桌宠同时读取本机 Codex 会话里的额度记录和在线查询结果。查询超时不会当作额度耗尽或恢复。如果查询失败且本机 HTTP 代理端口明确拒绝连接，桌宠会仅为这次额度查询尝试直连，不改系统代理设置。

Mac 版优先使用 `CODEX_PATH`，也会检查系统和用户「应用程序」里的 `Codex.app/Contents/Resources/codex`、PATH、Homebrew 及常见用户安装目录。基础联动默认读取 `~/.codex/sessions`，也支持 `CODEX_HOME`。如果只在终端中配置了 Node 版本管理器或自定义环境变量，请从该终端启动 `"/Applications/GPT Dragon Pet.app/Contents/MacOS/gpt-dragon-pet"`。

1. 要让龙娘区分思考、改代码和运行命令，请确保本机 Codex 和桌宠能从 PATH 找到 Node.js 18 或更新版本。
2. 右键龙娘，打开「Codex · 基础联动」，点击「安装 Codex 插件」。桌宠会把插件写到应用数据目录下的 `white-dragon-0.1.2`，再用 Codex CLI 添加本地源并安装。Windows 目录为 `%LOCALAPPDATA%\com.dragonpet.gpt`，Mac 目录为 `~/Library/Application Support/com.dragonpet.gpt`。Mac 自动安装时会把当前 Node 的完整路径写入插件命令，避免 Finder 和终端的 PATH 不一致。已安装可直接刷新状态。
3. 在 Codex 设置的 Hooks 页面或 CLI 的 `/hooks` 中检查 `dragon-pet@white-dragon` 的六个事件，自行决定是否信任。打开新对话测试。更改插件脚本后可能需要重新审核。
4. 发消息时托腮思考，调用 `apply_patch` 时敲键盘，运行 Shell 时展开护盾。最后一轮正常结束后哼歌，中断时直接待机。

Windows 上，桌宠会从本机 Codex 桌面日志匹配审批框的显示请求和答复。等待你允许或拒绝时龙娘会歪头，答复后恢复原来的动作。自动审核、长命令以及单独的 `PermissionRequest` 都不会触发。该提示依赖桌面端的日志格式，macOS、纯 CLI 和无法确认弹框时不自动提示。右键「演练：等待授权」仍可预览。

插件的异步脚本在本机接收 Codex 的 Hook 输入，仅转发事件类型、轮次及工具调用标识到 `127.0.0.1:17340/codex/v1`。不会向桌宠转发提示词、命令或工具输出，也不返回审批决定。请在同一台电脑运行桌宠和 Codex。桌宠关闭时丢弃事件。旧脚本可继续向根路径 POST JSON，请带 Content-Length，不支持浏览器跨来源请求。

也可以在源码根目录用 PowerShell 安装（和桌宠安装二选一）。

```powershell
codex plugin marketplace add .\codex-plugin
codex plugin add dragon-pet@white-dragon
```

若只想保留基础联动，可在 Codex 停用插件。参考 [Codex Hooks](https://learn.chatgpt.com/docs/hooks) 和 [本地插件目录](https://developers.openai.com/plugins/build/plugins)。

## 目录结构

- `public/sprites/`：桌宠运行时加载的全部 `1080p` WebP 透明序列帧图集与帧率配置 JSON（打包时自动内嵌进可执行文件，也支持外部同名覆盖）
- `assets/gpt_originals/`：ChatGPT 生成的各姿势原始绿幕立绘存档
- `assets/`：`1:1` 像素对齐后的 `16:9` 视频生成专用绿幕母本图
- `raw_videos/`：Google Flow (Veo) 生成导出的 `1080p` 原始绿幕 `.mp4` 视频母片存档
- `tools/veo_to_sprite.py`：绿幕线性解混去绿边 + 居中裁切 + WebP 图集打包脚本
- `tools/build_tail_touch.py`：用 `python -B .\tools\build_tail_touch.py` 从 48 fps 摸尾巴原片重建图集，保留甩尾时超出常规画幅的尾尖。
- `tools/build_head_tilt.py`：从现有 curious、idle 原片生成 116 帧、24 fps 的等待授权图集和透明动画。
- `codex-plugin/`：白龙娘插件源、清单和 Hooks 脚本。安装用的文件随桌宠一同编译进 Windows 和 Mac 程序。
- `tools/build_dissolve.py`：运行 `python -B .\tools\build_dissolve.py`，从 `assets/veo_dissolve_16x9.png` 生成 144 帧透明粒子动画。自带图集可直接播放，无需在桌宠运行时启动 Python。
- `src/` & `src-tauri/`：前端渲染状态机与 Rust 后端（鼠标穿透、Win32 和 Core Graphics 窗口落座、系统硬件监控、托盘与本地 HTTP 接口）

## 构建 Mac 安装包

将源码放到 GitHub 仓库根目录，保留隐藏的 `.github/workflows`、`codex-plugin/.agents` 和 `codex-plugin/plugins/dragon-pet/.codex-plugin`。运行只需要 `public/sprites` 里的成品素材，仓库不包含原始视频和立绘，素材制作脚本需另备原片。

在 GitHub 的 **Actions → Build macOS desktop pet → Run workflow** 手动运行。推送 `v*` 标签或在 `main` 更新该工作流时也会触发。工作流在 macOS 上运行测试，打包并挂载 DMG，检查双架构、签名、应用启动和本地事件接口。成功后从 Artifacts 下载 `WhiteDragonPet-macOS-universal`，里面是 DMG 和 SHA-256 校验文件。工作流没有发布权限。

也可在装有 Xcode 命令行工具、Node.js 22 和 Rust stable 的 Mac 上从项目根目录运行以下命令。

```sh
rustup target add aarch64-apple-darwin x86_64-apple-darwin
npm ci --registry=https://registry.npmjs.org --replace-registry-host=always
cargo test --manifest-path src-tauri/Cargo.toml --locked
npm run build:mac
```

安装包在 `src-tauri/target/universal-apple-darwin/release/bundle/dmg/`。发布前建议在 Mac 实测透明区域穿透、按住拖动、窗口遮挡与跟随、菜单栏唤回、额度演练和真实 Codex 插件事件。参考 [Tauri DMG 打包](https://v2.tauri.app/distribute/dmg/) 和 [GitHub Actions 构建](https://v2.tauri.app/distribute/pipelines/github/)。

## 本地开发与打包

环境要求：**Node.js 18+** 与 **Rust (stable)**。

```bash
# 1. 安装前端依赖
npm install

# 2. 开发热重载运行
npm run tauri dev

# 3. 打包正式版极简体积独立程序 / 安装包 (输出在 src-tauri/target/release/)
npm run tauri build
```
