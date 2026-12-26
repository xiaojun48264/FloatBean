//! 浮豆架构的可执行附录。只验证接口与状态规则，不启动桌面应用。
#![forbid(unsafe_code)]

use rune::{
	App, AppSpec, Cx, El, KeyPolicy, OverlayHandle, OverlayInput, OverlayOptions, OverlaySpec,
	SharedWindowSpec, Shortcut, Tray, TrayError, TraySpec, el,
};

use fb_core_check::{Event, Island};

pub fn poll_rule(s: Island, now_ms: u64) -> Island {
	s.step(Event::Tick, now_ms)
}

#[derive(Default)]
pub struct Shell {
	pub command_count: u32,
}

#[derive(Default)]
pub struct Region {
	pub expanded: bool,
}

fn shell_view(_: &Shell, _: &mut Cx<Shell>) -> El {
	el()
}

// 无样式的测试区域只检查 Rune 的元素命中和输入投递。
fn region_view(state: &Region, _: &mut Cx<Region>) -> El {
	let width = if state.expanded { 120.0 } else { 48.0 };
	el().size(160.0, 80.0).child(
		el().key("test/hit").size(width, 24.0).hit()
			.on_press(|s: &mut Region| s.expanded = !s.expanded),
	)
}

// 下列函数用于编译核对。测试不调用桌面接口，不注册热键，不访问真实桌面。
pub fn shell_contract() -> (App<Shell>, OverlayHandle<Region>) {
	let spec = AppSpec::new("architecture-check", (320.0, 240.0), Shell::default, shell_view);
	let mut app = App::new(spec).windowless();
	let options = OverlayOptions {
		keys: KeyPolicy::None,
		input: OverlayInput::Regions,
		exclude_from_capture: true,
		..Default::default()
	};
	let surface = OverlaySpec::new("island", (160.0, 80.0), region_view).options(options);
	let island = app.overlay(surface, Region::default());
	(app, island)
}

pub fn hide_contract(island: &OverlayHandle<Region>, notify: impl FnOnce() + Send + 'static) {
	island.set_input(OverlayInput::None);
	island.hide();
	island.after_hidden(move |_, _| notify());
}

pub fn update_contract(island: &OverlayHandle<Region>, expanded: bool) {
	island.update_if(move |s, _| {
		let changed = s.expanded != expanded;
		s.expanded = expanded;
		changed
	});
}

pub fn windows_contract(app: &App<Shell>) {
	let window = SharedWindowSpec::new("editor", "test", (320.0, 200.0), shell_view);
	let _ = app.handle().open_shared_window(window);
}

pub fn tray_contract(app: &App<Shell>, spec: TraySpec) -> Result<Tray, TrayError> {
	let handle = app.handle();
	Tray::new(spec, move |_| handle.update(|s, _| s.command_count += 1))
}

pub fn single_instance_contract(app_id: &str) -> bool {
	rune::single_instance(app_id)
}

pub fn shortcut_contract(app: &App<Shell>, chord: Shortcut) -> Result<(), rune::ShortcutError> {
	let handle = app.handle();
	let id = handle.register_shortcut(chord, |s, _| s.command_count += 1)?;
	handle.unregister_shortcut(id)
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn rune_region_in_memory() {
		let env = rune::Env { system_dark: true, scale: 1.5 };
		let mut rt = rune::Runtime::new(Region::default(), region_view, (160.0, 80.0), env);
		rt.frame(0.0);
		assert_eq!(rt.hit_regions().len(), 1);
		assert!((rt.hit_regions()[0][2] - 48.0).abs() < 0.01);
		let (x, y) = rt.find("test/hit").unwrap();
		rt.pointer_down(x, y);
		rt.pointer_up(x, y);
		for _ in 0..90 { rt.frame(1.0 / 60.0); }
		assert!(rt.state.expanded);
		assert!((rt.hit_regions()[0][2] - 120.0).abs() < 0.01);
	}

	#[test]
	fn rune_reads_rule_deadline() {
		let env = rune::Env { system_dark: false, scale: 1.0 };
		let mut rt = rune::Runtime::new(Region::default(), region_view, (160.0, 80.0), env);
		rt.frame(0.0);
		let armed = Island::Compact.step(Event::Enter, 0);
		for (ms, want) in [(299, 48.0), (300, 120.0)] {
			rt.update(|s, tx| {
				tx.instant();
				s.expanded = poll_rule(armed, ms) == Island::Expanded;
			});
			rt.frame(1.0 / 60.0);
			assert!((rt.hit_regions()[0][2] - want).abs() < 0.01);
		}
	}

	#[test]
	fn rune_parses_product_chords() {
		for raw in ["Alt+Shift+I", "Alt+Shift+A", "Alt+Shift+T", "Alt+Shift+D"] {
			assert!(raw.parse::<Shortcut>().is_ok(), "{raw}");
		}
	}
}
