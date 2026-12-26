# GPT 白龙娘桌宠 (GPT White Dragon Desktop Pet)

基于 **Tauri v2 (Rust + TypeScript + HTML5 2x Canvas)** 构建的轻量跨平台二次元「GPT 白龙娘」AI 桌面宠物。

## ✨ 核心特性

- **16 套桌宠动画**：
  - `idle`：日常待机呼吸慢眨眼与大幅摆尾
  - `humming`：闭眼开心摇头晃脑哼歌飘音符（自动加入日常待机轮换）
  - `curious`：好奇歪头微笑与乖巧点头
  - `head-tilt`：Codex 等待授权时侧头、眨眼再回正，使用待机摆尾。右键「演练：等待授权」可预览
  - `thinking`：名侦探单手托腮深度思考
  - `working`：圆框小眼镜飞速敲击客制化小键盘
  - `defensive`：防御式编程（展开环绕青蓝色六边形能量护盾专注敲笔记本电脑，在检测到本机 Codex 正在执行任务时自动触发）
  - `dissolve`：5 小时或本周额度耗尽时，从指尖、左上方龙角和尾尖开始消散。消失期间鼠标穿透，额度恢复时自动重聚。托盘点「显示龙娘 / 提前唤回」后，龙娘以半透明的灵魂形态继续互动，等耗尽的额度都恢复后渐变回实体。本次运行的同一轮耗尽只触发一次。右键「演练：消散与重聚」可预览，不改变真实额度。
  - `sleep`：闭眼静谧养神小憩
  - `fly`：迷你小龙翼扑腾全屏二维随机弧线巡航
  - `sit`：自动探测桌面窗口顶边飞上去落座、前后交替晃小短腿（支持窗口拖动实时跟随、Z 轴遮挡与体型净空智能检测）
  - `pat`：鼠标悬停头顶自动触发弯眼甜笑蹭手心
  - `tail-touch`：轻点露出的尾巴，她会转身把尾巴抱在怀里。按下时按当前帧判断，长按和拖动仍可拎起桌宠。
  - `tumble`：点击身子触发向后失衡“啪叽”跌坐在地上 `> <` 眼委屈抗议后轻快起身
  - `dragging`：按住左键抓住拎走时，在半空慌张扑腾双臂与交替乱蹬小短腿
  - `angry`：把漫游挡屏的她揪走扔到一边放下时，自动停掉漫游并双手叉腰气鼓鼓跺一下脚抗议
- **防死锁像素级鼠标穿透**：点击白龙娘与卡通云朵气泡可交互，周围透明区域 100% 穿透不挡底层软件。
- **原生 GPT / Codex 实时额度直连**：自动发现本机已登录的 Codex（支持桌面版、Microsoft Store 版、npm CLI 与 `CODEX_PATH` 环境变量，零密钥复制），每 60 秒后台静默刷新 `5小时` 与 `本周` 剩余额度及重置时间；启动自动播报、右键菜单红黄绿交通灯常驻显示，并在额度下降 `≥5%` 或低于 `20%` 时智能弹出云朵气泡提醒。
- **本地 Agent 状态实时联动 (`127.0.0.1:17340`)**：外部 CLI / AI 脚本发送一条 HTTP POST JSON 即可实时驱动白龙娘切换思考、敲代码等动作与台词。
- **免编译热重载与一键绿幕视频转换管线**：支持放入新的绿幕 `.mp4` 双击 `转换视频素材.bat` 一键转 WebP 图集并热重载。

## 在 Mac 上运行

Mac 版面向 macOS 12 及以上，使用同一个 Universal 安装包兼容 Apple Silicon 和 Intel。项目中的 Mac 适配仍需实机验证。

1. 打开构建生成的 `WhiteDragonPet-macOS-universal.dmg`，把 `GPT Dragon Pet.app` 拖到「应用程序」后启动。菜单栏图标可用于唤回、重置位置和退出，默认不在 Dock 中显示。
2. 右键或按住 Control 点龙娘打开菜单。长按可拎起，拖到另一个显示器后松开。漫游和重置按当前屏幕的可用区域定位。
3. 要试窗口落座，把普通窗口往下拖，让顶边距离菜单栏至少 280 点，并留出足够宽度。落座时仅使用 [Core Graphics 窗口信息](https://developer.apple.com/documentation/coregraphics/cgwindowlistcopywindowinfo(_:_:)) 中的几何和数字字段，不截屏、不读取窗口标题。目标被遮挡或最小化时龙娘会飞回。

当前采用 [Tauri 临时签名](https://v2.tauri.app/distribute/sign/macos/#ad-hoc-signing)，没有 Apple Developer ID 签名和公证。下载的版本可能被 macOS 拦截。仅在核实来源后按系统提示处理，不要关闭系统安全功能。

## Windows 和 macOS 上的 Codex 联动

打开 `GPT白龙娘桌宠.exe` 或 `GPT Dragon Pet.app` 即可使用基础联动。桌宠根据本机 Codex 会话日志里的任务起止事件显示护盾，额度查询单独运行。未安装插件也能使用。

Mac 版优先使用 `CODEX_PATH`，也会检查系统和用户「应用程序」里的 `Codex.app/Contents/Resources/codex`、PATH、Homebrew 及常见用户安装目录。基础联动默认读取 `~/.codex/sessions`，也支持 `CODEX_HOME`。如果只在终端中配置了 Node 版本管理器或自定义环境变量，请从该终端启动 `"/Applications/GPT Dragon Pet.app/Contents/MacOS/gpt-dragon-pet"`。

1. 要让龙娘区分思考、改代码、运行命令和等待授权，请确保本机 Codex 和桌宠能从 PATH 找到 Node.js 18 或更新版本。
2. 右键龙娘，打开「Codex · 基础联动」，点击「安装 Codex 插件」。桌宠会把插件写到应用数据目录下的 `white-dragon-0.1.1`，再用 Codex CLI 添加本地源并安装。Windows 目录为 `%LOCALAPPDATA%\com.dragonpet.gpt`，Mac 目录为 `~/Library/Application Support/com.dragonpet.gpt`。Mac 自动安装时会把当前 Node 的完整路径写入插件命令，避免 Finder 和终端的 PATH 不一致。已安装可直接刷新状态。
3. 在 Codex 设置的 Hooks 页面或 CLI 的 `/hooks` 中检查 `dragon-pet@white-dragon` 的六个事件，自行决定是否信任。打开新对话测试。更改插件脚本后可能需要重新审核。
4. 发消息时托腮思考，调用 `apply_patch` 时敲键盘，运行 Shell 时展开护盾，请求授权时歪头并提示。最后一轮正常结束后哼歌，中断时直接待机。并行任务优先显示等待授权。具体以 Codex 实际发出的事件为准，自动审批可能很快结束。

插件的异步脚本在本机接收 Codex 的 Hook 输入，仅转发事件类型、轮次及工具调用标识到 `127.0.0.1:17340/codex/v1`。不会向桌宠转发提示词、命令或工具输出，也不返回审批决定。请在同一台电脑运行桌宠和 Codex。桌宠关闭时丢弃事件。旧脚本可继续向根路径 POST JSON，请带 Content-Length，不支持浏览器跨来源请求。

也可以在源码根目录用 PowerShell 安装（和桌宠安装二选一）。

```powershell
codex plugin marketplace add .\codex-plugin
codex plugin add dragon-pet@white-dragon
```

若只想保留基础联动，可在 Codex 停用插件。参考 [Codex Hooks](https://learn.chatgpt.com/docs/hooks) 和 [本地插件目录](https://developers.openai.com/plugins/build/plugins)。

## 📂 目录结构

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

## 🚀 本地开发与打包

环境要求：**Node.js 18+** 与 **Rust (stable)**。

```bash
# 1. 安装前端依赖
npm install

# 2. 开发热重载运行
npm run tauri dev

# 3. 打包正式版极简体积独立程序 / 安装包 (输出在 src-tauri/target/release/)
npm run tauri build
```
