#![forbid(unsafe_code)]

use loom_compiler::{Options, libraries::Libraries};
use loom_render::{
    Frame,
    list::{Error, Surface},
    runtime::{Display, Grid, Size},
    scene_drawing::SceneDrawing,
    software::paint,
};
use loom_runtime::{
    display::{Affine, Command, Effect, MaskKind, Replicas, Scene, Shell, Step},
    layout::{
        engine::TextAnswer,
        page::{TextHost, TextItem},
    },
    model::Trust,
    page::{Page, Surface as PageSurface},
};

fn rect(x: f64, y: f64, width: f64, height: f64) -> Frame {
    Frame {
        x,
        y,
        width,
        height,
    }
}
fn shell(frame: Frame) -> Shell {
    Shell {
        frame,
        radii: [0.; 4],
        smooth: false,
    }
}
fn fill(frame: Frame, color: [f64; 4]) -> Step {
    Step::Fill {
        shell: shell(frame),
        color,
    }
}
fn group(effect: Effect, end: u32) -> Step {
    Step::Group { effect, end }
}
fn copy(count: u16, offset: [f64; 2], rotation: f64, scale: f64, opacity_step: f64) -> Replicas {
    Replicas {
        count,
        offset,
        rotation,
        scale,
        opacity_step,
        delay: 0.,
    }
}
fn scene(steps: impl IntoIterator<Item = Step>) -> Scene {
    let mut scene = Scene::default();
    scene.commands = steps
        .into_iter()
        .map(|step| Command {
            element: 0,
            instance: 0,
            step,
        })
        .collect();
    scene
}
fn render(scene: &Scene, scale: f32) -> Result<Vec<u8>, Error> {
    let frame = rect(0., 0., 80., 64.);
    let drawn = SceneDrawing::new(scene, frame, &(), &Display::default())?;
    Ok(paint(
        Surface {
            width: 80.,
            height: 64.,
            scale,
            effects: true,
        },
        drawn.list(),
        &drawn.content,
    )
    .expect("software raster")
    .bgra()
    .to_vec())
}
fn equal(a: &Scene, b: &Scene) {
    for scale in [1., 2.] {
        let a = render(a, scale).unwrap();
        let b = render(b, scale).unwrap();
        let differing = a
            .as_chunks::<4>()
            .0
            .iter()
            .zip(b.as_chunks::<4>().0)
            .filter(|(a, b)| a != b)
            .count();
        assert_eq!(differing, 0, "{scale}x");
        assert!(a.as_chunks::<4>().0.iter().any(|p| p[3] > 0));
    }
}

#[test]
fn copies_preserve_per_primitive_alpha_order_and_their_own_clip() {
    // The overlap of two faded children must be composed twice, not faded as
    // a group. Use a translucent source color to catch double alpha rounding.
    let red = [1., 0., 0., 0.3];
    let blue = [0., 0., 1., 0.7];
    let clip = rect(5., 5., 12., 12.);
    let a = scene([
        group(
            Effect::Replicate {
                copies: copy(2, [24., 0.], 0., 1., -0.5),
                frame: rect(0., 0., 24., 24.),
            },
            4,
        ),
        group(Effect::Clip(shell(clip)), 4),
        fill(rect(4., 4., 11., 11.), red),
        fill(rect(8., 8., 12., 12.), blue),
    ]);
    let b = scene([
        group(Effect::Clip(shell(clip)), 3),
        fill(rect(4., 4., 11., 11.), red),
        fill(rect(8., 8., 12., 12.), blue),
        group(Effect::Clip(shell(rect(29., 5., 12., 12.))), 6),
        fill(rect(28., 4., 11., 11.), [1., 0., 0., 0.15]),
        fill(rect(32., 8., 12., 12.), [0., 0., 1., 0.35]),
    ]);
    equal(&a, &b);
    let image = render(&a, 1.).unwrap();
    let pixel = |x: usize, y: usize| image.as_chunks::<4>().0[y * 80 + x];
    assert_eq!(pixel(30, 6)[3], 38); // 0.3*0.5*255 rounds to 38, not 39
    assert!(pixel(34, 9)[3] > 89); // two distinct source-over operations
    assert_eq!(pixel(42, 9)[3], 0); // copy's own clip moved with it
}

#[test]
fn accumulated_rotation_scale_and_offset_match_explicit_outline_coordinates() {
    fn path(index: u32) -> Step {
        Step::Path {
            path: index,
            frame: rect(0., 0., 80., 64.),
            fits: false,
            fill: Some([1., 0.3, 0., 1.]),
            even_odd: false,
            stroke: None,
        }
    }
    let mut a = scene([
        group(
            Effect::Replicate {
                copies: copy(3, [6., 4.], std::f64::consts::FRAC_PI_2, 0.5, 0.),
                frame: rect(10., 10., 20., 20.),
            },
            2,
        ),
        path(0),
    ]);
    a.paths.push("M14 16 L20 16 L20 20 L14 20 Z".into());
    let mut b = scene([path(0), path(1), path(2)]);
    b.paths.extend([
        "M14 16 L20 16 L20 20 L14 20 Z".into(),
        "M28 21 L28 24 L26 24 L26 21 Z".into(),
        "M25.5 28 L24 28 L24 27 L25.5 27 Z".into(),
    ]);
    equal(&a, &b);
}

#[test]
fn a_rotated_copy_clips_in_its_own_space() {
    let transform = Affine::turned(std::f64::consts::FRAC_PI_2).then(Affine::moved(60., 0.));
    let a = scene([
        group(
            Effect::Replica {
                transform,
                opacity: 1.,
            },
            3,
        ),
        group(Effect::Clip(shell(rect(4., 6., 12., 8.))), 3),
        fill(rect(0., 0., 80., 64.), [0., 1., 0., 1.]),
    ]);
    let b = scene([fill(rect(46., 4., 8., 12.), [0., 1., 0., 1.])]);
    equal(&a, &b);
}

#[test]
fn a_mask_recounts_the_expanded_body_or_stencil() {
    let mask = |end, stencil| {
        group(
            Effect::Mask {
                kind: MaskKind::Content,
                bounds: rect(0., 0., 80., 64.),
                operand: 0,
                stencil,
            },
            end,
        )
    };
    let repeated = |end| {
        group(
            Effect::Replicate {
                copies: copy(2, [18., 0.], 0., 1., 0.),
                frame: rect(0., 0., 20., 20.),
            },
            end,
        )
    };
    let full = fill(rect(0., 0., 80., 64.), [1., 0., 0., 1.]);
    let a = fill(rect(2., 2., 8., 8.), [1.; 4]);
    let b = fill(rect(20., 2., 8., 8.), [1.; 4]);
    equal(
        &scene([mask(4, 2), full, repeated(4), a]),
        &scene([mask(4, 2), full, a, b]),
    );
    equal(
        &scene([mask(4, 3), repeated(3), a, full]),
        &scene([mask(4, 3), a, b, full]),
    );
}

struct Host;
impl loom_runtime::access::AccessHost for Host {}
impl TextHost for Host {
    fn text(&mut self, _: TextItem<'_>, _: f64) -> TextAnswer {
        panic!("unexpected text")
    }
    fn image(&mut self, _: &str) -> Size {
        panic!("unexpected image")
    }
}
fn compiled(source: &str) -> Vec<u8> {
    loom_compiler::compile(
        source,
        &Options {
            trust: loom_compiler::Trust::App,
            prelude: None,
            libraries: &Libraries::standard(),
            resolver: None,
            source_id: None,
            lints: false,
            pixels: false,
        },
    )
    .unwrap()
    .document
    .encoded()
    .unwrap()
}
fn actual_page(source: &str, scale: f32, dark: bool, rtl: bool, times: &[f64]) -> Vec<Vec<u8>> {
    let bytes = compiled(source);
    let surface = |now| PageSurface {
        viewport: Size {
            width: 80.,
            height: 64.,
        },
        now,
        dark,
        right_to_left: rtl,
        grid: Grid {
            backing: f64::from(scale),
            ..Default::default()
        },
        ..Default::default()
    };
    let mut page = Page::open_bytes(&bytes, Trust::App, &[], &[], surface(0.), &mut Host).unwrap();
    times
        .iter()
        .map(|&time| {
            let shot = page.step(&[], &[], surface(time), &mut Host).unwrap();
            let scene = shot.display.drawing().unwrap();
            let drawing =
                SceneDrawing::new(scene, rect(0., 0., 80., 64.), &(), shot.display).unwrap();
            paint(
                Surface {
                    width: 80.,
                    height: 64.,
                    scale,
                    effects: true,
                },
                drawing.list(),
                &drawing.content,
            )
            .unwrap()
            .bgra()
            .to_vec()
        })
        .collect()
}

#[test]
fn genuine_compiled_delayed_gallery_ring_remains_visible_and_changes_at_both_scales() {
    let gallery = r##"ZStack { Circle().frame(width: 8, height: 8).fill(.accent).offset(y: -26).keyframes(opacity: [1, 0.15], duration: 1, repeat: true) }.frame(width: 70, height: 70).replicate(count: 12, rotation: 30, delay: 0.083).id("replicate")"##;
    for scale in [1., 2.] {
        for (dark, rtl) in [(false, false), (true, false), (false, true)] {
            let frames = actual_page(gallery, scale, dark, rtl, &[0., 0.2, 0.5, 0.8]);
            assert!(
                frames
                    .iter()
                    .all(|f| f.as_chunks::<4>().0.iter().any(|p| p[3] != 0))
            );
            assert!(
                frames.windows(2).any(|p| p[0] != p[1]),
                "{scale}x dark={dark} rtl={rtl}"
            );
        }
    }
}

#[test]
fn unsupported_drawing_and_exponential_expansion_fail_closed() {
    let replica = |count, end| {
        group(
            Effect::Replicate {
                copies: copy(count, [0., 0.], 0., 1., 0.),
                frame: rect(0., 0., 20., 20.),
            },
            end,
        )
    };
    let a = fill(rect(4., 4., 10., 10.), [1.; 4]);
    assert_eq!(
        render(&scene([replica(2, 3), group(Effect::Blur(3.), 3), a]), 1.),
        Err(Error::Effect)
    );
    assert_eq!(
        render(&scene([replica(u16::MAX, 3), replica(u16::MAX, 3), a]), 1.),
        Err(Error::Limit)
    );
    let invalid = group(
        Effect::Replica {
            transform: Affine::moved(f64::NAN, 0.),
            opacity: 1.,
        },
        2,
    );
    assert_eq!(render(&scene([invalid, a]), 1.), Err(Error::Geometry));
}

#[test]
fn actual_compiled_delay_places_each_copy_at_its_own_time() {
    // Same moving fixture and t=.5 expectation as the existing Swift
    // ReplicateTests.testDelayShiftsTheAnimationsOfEveryCopy.
    let source = r##"ZStack { ZStack { Rect().fill("#ff0000").frame(width: 12, height: 20).keyframes(x: [0, 80], duration: 1, repeat: false) }.frame(width: 60, height: 60).replicate(count: 3, y: 24, delay: 0.25) }.frame(width: 200, height: 160)"##;
    let bytes = compiled(source);
    for scale in [1., 2.] {
        let surface = |now| PageSurface {
            viewport: Size {
                width: 200.,
                height: 160.,
            },
            now,
            grid: Grid {
                backing: scale,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut page =
            Page::open_bytes(&bytes, Trust::App, &[], &[], surface(0.), &mut Host).unwrap();
        let _ = page.snapshot().unwrap();
        let shot = page.step(&[], &[], surface(0.5), &mut Host).unwrap();
        let drawing = SceneDrawing::new(
            shot.display.drawing().unwrap(),
            rect(0., 0., 200., 160.),
            &(),
            shot.display,
        )
        .unwrap();
        let list = drawing.list();
        let frames: Vec<_> = list
            .commands
            .iter()
            .filter_map(|c| match *c {
                loom_render::list::Command::Quad(i)
                    if list.quads[i as usize].color == 0xff0000ff =>
                {
                    Some(list.quads[i as usize].shape.frame)
                }
                _ => None,
            })
            .collect();
        assert_eq!(
            frames,
            [
                rect(134., 70., 12., 20.),
                rect(114., 94., 12., 20.),
                rect(94., 118., 12., 20.)
            ],
            "{scale}x"
        );
    }
}

#[test]
fn a_faded_transformed_mask_does_not_fade_the_stencil_twice() {
    let transform = Affine::turned(std::f64::consts::FRAC_PI_2).then(Affine::moved(60., 0.));
    let mask = |bounds, end, stencil| {
        group(
            Effect::Mask {
                kind: MaskKind::Content,
                bounds,
                operand: 0,
                stencil,
            },
            end,
        )
    };
    let a = scene([
        group(
            Effect::Replica {
                transform,
                opacity: 0.5,
            },
            4,
        ),
        mask(rect(0., 0., 80., 64.), 4, 3),
        fill(rect(4., 4., 24., 16.), [1., 0., 0., 1.]),
        fill(rect(8., 8., 12., 8.), [1.; 4]),
    ]);
    let b = scene([
        mask(rect(0., 0., 80., 64.), 3, 2),
        fill(rect(40., 4., 16., 24.), [1., 0., 0., 0.5]),
        fill(rect(44., 8., 8., 12.), [1.; 4]),
    ]);
    equal(&a, &b);
    let image = render(&a, 1.).unwrap();
    assert_eq!(image.as_chunks::<4>().0[10 * 80 + 48][3], 128);
}
