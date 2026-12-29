# 视觉细节专项验收 · 2026-12-29

Windows、GTX 1650 SUPER、DX12，Rune 默认字体、深色编辑器与白色截图译文卡，离屏 2×。复核[旧编辑器](evidence/windows-desktop-20261229/tools.png)、[首次贴图失败画面](evidence/windows-desktop-20261229/sticker.png)、[原片对照](FloatBean-Island-Visual.md)和产品第 12 节。按架构只修改 fb-ui。下表均为同机同输入生产视图的独立 PNG，未采集桌面、剪贴板或真实译文。

| 场景 | 修改前 | 复测 | 核对结果 |
| --- | --- | --- | --- |
| 编辑器 1800×1360 | [前](evidence/visual-detail/edit-before.png) | [后](evidence/visual-detail/edit-after.png) | 工具从纯文字改为圆角按钮，当前箭头有勾和薄荷绿底，复制主操作突出，性能项保留勾选标记。预览等比居中。 |
| 截图译文 1800×1360 | [前](evidence/visual-detail/result-before.png) | [后](evidence/visual-detail/result-after.png) | 保留白卡蓝按钮，文字居中。复制按钮底色取样由 #3F99EA 改为 #1555B6，按 sRGB 相对亮度计算与白字对比度由 3.02∶1 提高到 6.98∶1。复核时发现初版间隔调大过头，修正后在 y=714、880 扫描关闭和复制底色右界，从 x=1375、1367 对齐至 1375。 |
| 贴图菜单 700×80 | [前](evidence/visual-detail/menu-before.png) | [后](evidence/visual-detail/menu-after.png) | 原编号紧挨复制，现留 70 逻辑像素并截断超长编号。四个按钮区分边界，关闭使用暗红底，贴图像素层不变。 |
| 灵动岛满载 1100×680 | [前](evidence/visual-detail/island-before.png) | [后](evidence/visual-detail/island-after.png) | 230×37 胶囊内分隔线从 128 移至 133，左右 100% 读数完整。 |

## 复现与回归

在仓库根目录运行下列命令。编辑器由代码生成 640×240 色块和固定短句。菜单使用[测试入口](evidence/visual-detail/menu_fixture.rs.txt)，复用生产 sticker.rs，事件出口空置，仅在临时构建时将入口复制到 crates/fb-ui/examples/menu_fixture.rs。生产构建不包含它。

```powershell
cargo run --offline --locked -p fb-ui --example editor_preview -- --snap artifacts/edit.png --scene edit
cargo run --offline --locked -p fb-ui --example editor_preview -- --snap artifacts/result.png --scene result
cargo run --offline --locked -p fb-ui --example island_preview -- --snap artifacts/maximum.png --scene maximum
cargo run --offline --locked -p fb-ui --example menu_fixture -- --snap artifacts/menu.png
cargo test --offline --locked -p fb-ui
cargo clippy --offline --locked -p fb-ui --all-targets -- -D warnings
```

112 项测试通过，Clippy 通过。新增纵图长译文居中、卡片不盖图、按钮对齐及底部可见检查，另以最大 u64 编号检查四个菜单命中区和返回图片。满载读数与分隔线两侧空隙各至少 6 逻辑像素。横滑前测在点击 GPU 后推进 11 帧（60 Hz），旧总览 x=−88.86，不透明度 0.673。离场改为先快后慢，保留 390 ms 位移，复测同一时刻不透明度在 0.2–0.4，位移仍在原容差内。该断言测总览层，不能证明悬停蓝底完全消失。

## 未签收

未启动原生覆盖窗或驱动用户输入。独立划词卡、混合 DPI、真实 200% 桌面、系统辅助技术、首次贴图及跨屏复位、新版横滑录屏和曲线图例逐帧对照待验。菜单样例不涉及首贴提交。V01 仍受阻，C04、Q01 仍失败，保留[不发布结论](T23-release-candidate.md)。
