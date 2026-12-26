//! 仅为编译与链接计时。没有事件循环，不启动应用或访问桌面。
#![forbid(unsafe_code)]

fn main() {
	let (_app, _handle) = fb_ui_check::shell_contract();
}
