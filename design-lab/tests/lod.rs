#[test]
fn motion_levels_reuse_density_and_keep_the_center_fixed() {
    let mut levels = std::collections::HashSet::new();
    for i in 0..100 {
        let v = view(-367.25, 72.5, 1. + i as f32 * 0.01);
        let work = motion_view(v, W, H);
        assert!((1. ..=1.31).contains(&(work.scale / v.scale)));
        let center = |x: View| [(W * 0.5 - x.x) / x.scale, (H * 0.5 - x.y) / x.scale];
        for (a, b) in center(v).into_iter().zip(center(work)) {
            assert!((a - b).abs() < 0.001);
        }
        levels.insert(work.scale.to_bits());
    }
    assert!(levels.len() <= 4);
}

#[test]
fn a_complete_zoom_waits_for_a_coherent_upload_and_keeps_editing_live() {
    let canvas = board(120);
    let node = node();
    let mut cache = CanvasCache::default();
    let first = view(-10., -10., 1.);
    let zoom = view(-123., -87., 1.18);
    cache
        .get_panned(node, &canvas, first, W, H, 1., false)
        .unwrap();
    cache
        .get_panned(node, &canvas, zoom, W, H, 1., false)
        .unwrap();
    let mut out = Vec::new();
    assert!(
        cache
            .get_tiles(node, &canvas, zoom, W, H, 1., false, 0, &mut out)
            .unwrap()
    );
    assert!(out.iter().any(|(_, p)| p.scaled));
    assert!(cache.pyramids[&node].covered);
    let mut staged = false;
    for frame in 1..240 {
        cache.tile_uploaded(frame, Duration::from_millis(1));
        out.clear();
        let more = cache
            .get_tiles(node, &canvas, zoom, W, H, 1., false, frame, &mut out)
            .unwrap();
        if !more {
            break;
        }
        assert!(out.iter().any(|(_, p)| p.scaled));
        assert!(out.iter().all(|(_, p)| p.scaled || p.rect[2] == 0.));
        staged |= out.iter().any(|(_, p)| p.rect[2] == 0.);
        std::thread::sleep(Duration::from_millis(3));
    }
    assert!(staged);
    assert!(same(
        &composed(&out, 1.),
        &raster(&canvas, zoom, [0, 0], 1.),
        1.
    ));
    let edited = board(177);
    let done = settled(&mut cache, node, &edited, zoom, 1.);
    assert!(same(
        &composed(&done, 1.),
        &raster(&edited, zoom, [0, 0], 1.),
        1.
    ));
}

#[test]
fn synchronous_capture_during_a_gesture_is_exact() {
    let canvas = board(51);
    let node = node();
    let mut cache = CanvasCache::default();
    cache
        .get_panned(node, &canvas, view(0., 0., 1.), W, H, 1., false)
        .unwrap();
    for z in [1.2, 1.25, 1.31, 0.89, 1.02] {
        let v = view(-20., -35., z);
        cache.get_panned(node, &canvas, v, W, H, 1., false).unwrap();
        cache
            .get_tiles(node, &canvas, v, W, H, 1., false, 0, &mut Vec::new())
            .unwrap();
    }
    let v = view(-154.5, -107., 1.37);
    let mut out = Vec::new();
    assert!(
        !cache
            .get_tiles(node, &canvas, v, W, H, 1., true, 1, &mut out)
            .unwrap()
    );
    assert!(same(
        &composed(&out, 1.),
        &raster(&canvas, v, [0, 0], 1.),
        1.
    ));
}

#[test]
fn partial_tile_remainders_never_double_paint_translucent_pixels() {
    let mut holes = Vec::new();
    let place = Placement {
        rect: [10., 12., 30., 20.],
        uv: [0.; 4],
        scaled: true,
    };
    remainder([0., 0., 100., 80.], place, 2., &mut holes);
    assert_eq!(holes.len(), 4);
    for x in 0..100 {
        for y in 0..80 {
            let (u, v) = (x as f32 + 0.5, y as f32 + 0.5);
            let painted = (20..80).contains(&x) && (24..64).contains(&y);
            let count = holes
                .iter()
                .filter(|r| (r[0]..r[2]).contains(&u) && (r[1]..r[3]).contains(&v))
                .count();
            assert_eq!(count + usize::from(painted), 1);
        }
    }
}
