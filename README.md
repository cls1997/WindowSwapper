# WindowSwapper

Windows 托盘工具，用于交换指定的两块屏幕上的窗口。在 Windows 10 1703 或更新版本上运行。

1. 使用 Rust 2024 和 Windows MSVC 工具链运行 `cargo build --release --locked`。
2. 启动 `target\release\win-swapper.exe`，在系统托盘右键单击 WindowSwapper。
3. 打开设置并选择两块屏幕。首次运行如恰有两块屏幕，工具会自动选定。
4. 按默认快捷键 `Alt + Shift + X`，或从托盘选择“立即执行互换”。

默认每块屏幕最多移动一个匹配窗口，只有一侧匹配时也会移动。勾选“交换所有匹配窗口”可启用批量模式。快捷键输入框支持修饰键搭配字母、数字、方向键及部分功能键。已有系统或应用快捷键可能无法注册。

点击“从窗口选择”，在列表中按进程名和标题找到目标窗口。选中后会自动填入“排除进程”规则，点击“添加”并保存即可排除该进程名下的所有窗口。每次打开列表都会刷新，已最小化的窗口也可选择。也可以手动选择“排除进程”，输入 `chrome.exe` 或 `chrome`，点击“添加”并保存。进程名按完整的 .exe 文件名匹配，忽略大小写。每个进程添加一条规则，例如 `{"kind":"exclude_process","pattern":"chrome.exe"}`。读取不到进程名时继续检查后续规则。要始终排除某个进程，请将它移到所有包括规则之前。

标题正则支持添加多条“包括”或“排除”规则，用“上移”和“下移”调整优先级。第一条命中规则决定结果。有包括规则时，标题需要命中一条包括规则才能参与交换。只有排除规则时，未命中的标题仍可参与。清空列表即可取消标题筛选。旧版正则自动转换为排除在前、包括在后的规则列表。

在设置中点击“预览将移动的窗口”，即可用当前填写的设置查看会移动的窗口、移动方向和需确认缩小的窗口。每次点击都会重新扫描。

同一 Windows 登录会话中只运行一个实例。重复启动时，第二个实例显示提示并退出。

普通窗口按目标缩放率保持逻辑宽高，贴靠窗口按目标工作区重建对应区域。需要缩小时，确认前不会移动任何窗口。应用自身可以限制窗口大小或位置，工具会报告未能按计划移动的窗口。

预览将符合条件的无边框全屏窗口标为“无边框全屏”。交换时按目标屏的完整区域定位，窗口各方向的像素尺寸至少保持原值。目标屏较小时，超出部分会延伸到屏幕边界之外。

运行配置位于 `%LOCALAPPDATA%\WinSwapper\config.json`。仓库中的 `config.json` 是配置示例。手动修改运行配置后，在托盘选择“重新加载配置”。

## 验证

- `cargo fmt --check`
- `cargo check --locked`
- `cargo test --locked`
- `cargo clippy --all-targets --locked -- -D warnings`
- `cargo build --release --locked`

在有两块显示器的 Windows 桌面上，可运行
`cargo test --locked moves_test_window_between_real_monitors -- --ignored`。
这项测试只移动临时测试窗口，验证普通窗口、最大化还原和四分屏布局。

## 发布

在包含发布工作流的提交上打标签，再推送该标签到 GitHub。

```powershell
git tag -a v0.1.0 -m "WindowSwapper v0.1.0"
git push origin v0.1.0
```

仓库的 Releases 页面会出现带有 `win-swapper-windows-x86_64.exe` 的发行版。标签支持带或不带 `v` 前缀。含预发行标识的标签（例如 `v0.2.0-rc.1`）会发布为预发行版。

## 检查与安装更新

GitHub Release 发行版启动时会在后台检查最新正式版，也可以从托盘选择“检查更新”。发现新版后会自动下载并验证 GitHub 提供的 SHA-256，随后询问是否重启安装。选择稍后可继续使用，程序目录需要允许写入才能安装。

发布工作流会在构建时写入 GitHub 仓库和当前标签。手动构建时，可以设置 `WINDOW_SWAPPER_GITHUB_REPO`（如 `owner/repo`）和 `WINDOW_SWAPPER_RELEASE_VERSION`。更新检查适用于公开 GitHub 仓库。
