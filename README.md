# x11-waydroid

**在纯 X11 桌面上运行 Waydroid。**
用一个 Rust 写的会话管理器替代 Waydroid 自带的 `session_manager.py`：没有 Wayland 合成器时，
自动拉起一个嵌套的 Weston（x11 backend）给容器当 Wayland display。

> Run Waydroid on an X11 desktop: a Rust session manager that spawns a nested Weston
> (x11-backend) when no Wayland socket exists, plus the patch set to install it.

---

## 架构

| 组件 | 位置 | 作用 |
|---|---|---|
| `waydroid-session` | `/usr/lib/waydroid/waydroid-session`（Rust） | 会话管理器：占 `id.waydro.Session`、显示决策、X11 下起嵌套 Weston、调 `ContainerManager.Start(session)`、提供 `id.waydro.SessionManager.Stop`、处理 SIGHUP/SIGINT/SIGTERM/SIGUSR1 与会话总线断开、管理 services helper |
| `waydroid-display-rs` | `crates/waydroid-display-rs`（PyO3 crate，静态链接进上面两个二进制） | `session_wayland_display` / `wayland_socket_path` / `weston_command` / `display_size` / `plan_session_display` 的 Rust 移植 |
| `waydroid-x11` | `~/.local/bin/waydroid-x11`（Rust CLI） | 独立包装：`--dry-run` 打印计划，或直接跑「决策 + 启动」 |
| `session_services.py` | `/usr/lib/waydroid/tools/session_services.py` | 会话服务 helper（user_manager / clipboard / notification，仍依赖 gbinder+GLib），由 Rust 会话管理器拉起，解锁时在 stdout 打 `UNLOCKED` |
| `session_manager.py`（补丁） | `/usr/lib/waydroid/tools/actions/session_manager.py` | `start()` 变成 `os.execv(waydroid-session, ...)`；`stop()` 仍走 D-Bus `Stop`（打到 Rust 对象上） |

```
waydroid-x11-launch
  └─ waydroid-session start --background false --on-unlock waydroid show-full-ui
       ├─ weston --backend=x11-backend.so --shell=kiosk-shell.so --socket=waydroid-x11-0 --width=480 --height=960
       ├─ python3 -m tools.session_services        (user_manager / clipboard / notification)
       └─ ContainerManager.Start → lxc-start → Android
```

`unlocked_cb` 的替代：把「解锁后要做什么」变成命令行参数
`--on-unlock waydroid show-full-ui`（或 `waydroid app launch <pkg>`），helper 打印 `UNLOCKED` 时执行。

## 仓库结构

```
crates/waydroid-session/      Rust 会话管理器（替代 tools/actions/session_manager.py）
crates/waydroid-x11/          CLI：waydroid-x11
crates/waydroid-display-rs/   显示决策的 Rust 移植（PyO3），rust-anything 生成 + 录制用例
patches/                      安装进系统的 Python 补丁
reference/                    waydroid 1.6.x Python 源码快照（移植/对比的基准）
scripts/                      install.sh / uninstall.sh / waydroid-x11-launch / test-x11-sim.sh
```

## 依赖

- waydroid ≥ 1.6（`repo.waydro.id`，本机在 1.6.3 上验证）
- weston ≥ 9，且 `kiosk-shell.so` 存在（`/usr/lib/x86_64-linux-gnu/weston/kiosk-shell.so`）
- Rust 1.97+（`waydroid-display-rs` 用 edition 2024）
- 运行期：`waydroid`、`weston`、`dbus`

## 构建

```sh
cargo build --release --manifest-path crates/waydroid-session/Cargo.toml
cargo build --release --manifest-path crates/waydroid-x11/Cargo.toml
```

## 安装

```sh
./scripts/install.sh
```

`install.sh` 先把要覆盖的文件备份到 `~/.local/share/x11-waydroid/backup/<时间戳>/`，然后：

| 目标 | 来源 |
|---|---|
| `/usr/lib/waydroid/waydroid-session` | `crates/waydroid-session/target/release/waydroid-session` |
| `/usr/lib/waydroid/tools/actions/session_manager.py` | `patches/session_manager.py.patched` |
| `/usr/lib/waydroid/tools/services/user_manager.py` | `patches/user_manager.py.patched` |
| `/usr/lib/waydroid/tools/session_services.py` | `patches/session_services.py` |
| `~/.local/bin/waydroid-x11-launch` | `scripts/waydroid-x11-launch` |
| `~/.local/share/applications/waydroid-x11.desktop` | `scripts/waydroid-x11.desktop`（安装时替换路径） |

装完 `waydroid session stop` 再启动一次即可。

> [!IMPORTANT]
> **不要关闭那个 Weston 窗口（点 ×）** —— 嵌套 Weston 是 Android 唯一的 Wayland 显示输出。
> 会话管理器会监视它：一旦 Weston 退出，就停止整个会话和容器；桌面入口随后又自动拉起新会话，
> 表现就是「Waydroid 不停重启」。需要藏起来就**最小化**，别关闭。
>
> 也**不要试图在 Weston 退出后只重启 Weston 来保住容器**：容器里的 hwcomposer 仍连着旧 socket，
> 会报 `Couldn't open Wayland display`，SurfaceFlinger 挂掉，画面直接黑屏 —— 只能整个会话重启。
> 这是设计取舍，不是 bug。

## 用法

```sh
waydroid-x11-launch      # 启动：会话已在则直接 show-full-ui，否则后台起 waydroid-session
waydroid-x11 --dry-run   # 只打印显示决策的 JSON 计划
waydroid-x11             # 直接跑 CLI（决策 + 执行，默认命令 waydroid session start）
waydroid session stop    # 停止
```

`waydroid-x11` 选项：`--width` / `--height` / `--socket` / `--timeout` / `--dry-run` / `--verbose`，
`-- COMMAND` 自定义会话命令。桌面入口 `Waydroid`（右键有 *Stop Waydroid*）。

## 显示决策

`plan_session_display(wayland_display, xdg_runtime_dir, x11_display, socket_exists)`：

- 有可用的 Wayland socket → `{"action":"use", ...}`（与原版行为一致）
- 没有 socket 但有 `DISPLAY` → `{"action":"weston", ...}`，起嵌套 weston，`WAYLAND_DISPLAY=waydroid-x11-0`
- 都没有 → `{"action":"error", "message":"Wayland socket ... doesn't exist; are you running a Wayland compositor?"}`

「socket 可用」的判断是 **connect 成功**，不是文件存在 —— 上一次 Wayland 会话残留的 socket
文件会让原版逻辑误判（见踩坑 1）。

## 踩过的坑（都已修）

1. **残留 wayland-0 socket**：从 Wayland 会话退出后 socket 文件还在，`os.path.exists()` 为真 →
   容器 bind 了死 socket → `Couldn't open Wayland display`。现在要 connect 成功才算可用。
2. **Weston desktop-shell 最大化**到 1280x688，和 Waydroid 的 480x960 buffer 不符 →
   xdg-shell 协议错误断连 → SurfaceFlinger 崩溃循环。改用 `--shell=kiosk-shell.so`，
   输出尺寸取 `waydroid.cfg` 的 `persist.waydroid.width/height`。
3. **zbus 的 `Builder::name()` 不会在名字被占时报错**（返回 `InQueue`），导致第二个实例
   以为自己是会话。改成 `conn.request_name_with_flags(..., DoNotQueue)` 并检查回复
   （`PrimaryOwner`/`AlreadyOwner` 才算拿到），否则按 `Session is already running` 处理。
4. **services helper 的 dbus/GLib**：必须 `DBusGMainLoop(set_as_default=True)` + 一个跑着的
   `GLib.MainLoop` 线程；服务线程阻塞在 gbinder 里不会退出，所以 helper 结束用 `os._exit(0)`。
5. **反复重启后容器网络栈会损坏**：veth 显示 UP、有 IP/路由，但内核拒发包（`ip route get`
   返回 `Network is unreachable`、路由 `Use=0`、宿主 ARP 无应答），导致 adb 连不上
   （`No route to host`）。重配 eth0 无效，需重启容器网络：
   ```sh
   sudo systemctl restart waydroid-container
   waydroid-x11-launch          # 重新拉起会话
   adb connect 192.168.240.112:5555
   ```
   根因通常还是 Weston 窗口被关引起的连锁重启，所以见上面的 IMPORTANT。

## 可选：开屏灰屏（kiosk-shell 硬编码背景）

Weston 窗口刚出现、Android 还没画第一帧时会闪一下灰 `(127,127,127)`。weston 9 的
`kiosk-shell.so` 把背景色硬编码成 float 0.5（`.rodata` 偏移 `0x6398`），不读 weston.ini。
把该处 `00 00 00 3f` 改成 `00 00 00 00` 即变纯黑；`apt upgrade weston` 会覆盖这个 patch。

## 验证

```sh
./scripts/test-x11-sim.sh     # Xephyr 模拟纯 X11，检查嵌套 weston + socket 是否起来

cd crates/waydroid-display-rs
rust-anything diff . && rust-anything gate .
```

`waydroid-display-rs`：40/40 录制用例一致，208 条 held-out 一致，57/57 行覆盖。

## 卸载

```sh
./scripts/uninstall.sh        # 用最近一次备份还原（不给参数就用最新的备份目录）
```

## License

GPL-3.0-or-later —— 派生自 Waydroid 的 `tools/actions/session_manager.py`（原文件 SPDX 即
`GPL-3.0-or-later`），因此本项目沿用同一许可。
