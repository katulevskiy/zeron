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

#[test]
fn large_edit_uploads_in_budget_and_the_visible_change_is_atomic() {
    let mut cache = CanvasCache::default();
    let node = node();
    let first = board(30);
    let next = board(210);
    let v = view(-80., -140., 1.);
    cache
        .get_panned(node, &first, view(0., 0., 1.), W, H, 1., false)
        .unwrap();
    cache.get_panned(node, &first, v, W, H, 1., false).unwrap();
    let original = settled(&mut cache, node, &first, v, 1.);
    let mut uploaded: std::collections::HashSet<_> = original.iter().map(|(r, _)| r.id).collect();
    let visible = |items: &[(Raster, Placement)]| {
        items
            .iter()
            .filter(|(_, p)| p.rect[2] > 0.)
            .map(|(r, _)| r.id)
            .collect::<Vec<_>>()
    };
    let old_ids = visible(&original);
    assert!(old_ids.len() >= 4);
    let mut batches = 0;
    for frame in 1..500 {
        cache.tile_uploaded(frame, Duration::from_millis(1));
        assert_eq!(cache.tile_uploads(frame), 1);
        let mut out = Vec::new();
        let pending = cache
            .get_tiles(node, &next, v, W, H, 1., false, frame, &mut out)
            .unwrap();
        let added = out.iter().filter(|(r, _)| uploaded.insert(r.id)).count();
        assert!(added <= 1, "one upload left but the edit submitted {added}");
        batches += added;
        if !pending {
            assert!(batches >= 4);
            assert!(same(&composed(&out, 1.), &raster(&next, v, [0, 0], 1.), 1.));
            return;
        }
        assert_eq!(visible(&out), old_ids);
        std::thread::sleep(Duration::from_millis(3));
    }
    panic!("the edit never appeared");
}

#[test]
fn moving_the_camera_interrupts_an_edit_and_settles_on_the_latest_drawing() {
    let mut cache = CanvasCache::default();
    let node = node();
    let first = board(30);
    let edited = board(100);
    let newest = board(210);
    let v = view(-80., -140., 1.);
    cache
        .get_panned(node, &first, view(0., 0., 1.), W, H, 1., false)
        .unwrap();
    cache.get_panned(node, &first, v, W, H, 1., false).unwrap();
    let _ = settled(&mut cache, node, &first, v, 1.);
    cache.tile_uploaded(1, Duration::from_millis(3));
    for change in [&edited, &newest] {
        assert!(
            cache
                .get_tiles(node, change, v, W, H, 1., false, 1, &mut Vec::new())
                .unwrap()
        );
        assert!(cache.pyramids[&node].assembling);
    }
    let moved = view(-120., -165., 1.);
    cache
        .get_tiles(node, &newest, moved, W, H, 1., false, 2, &mut Vec::new())
        .unwrap();
    assert!(!cache.pyramids[&node].assembling);
    assert!(Arc::ptr_eq(&cache.pyramids[&node].drawing, &newest));
    let out = settled(&mut cache, node, &newest, moved, 1.);
    assert!(same(
        &composed(&out, 1.),
        &raster(&newest, moved, [0, 0], 1.),
        1.
    ));
}

#[test]
fn forecast_preserves_the_zoom_anchor_in_both_directions() {
    let prev = [W, H, 1., -15., -42., 1.];
    let (px, py) = (W * 0.28, H * 0.79);
    for z in [1.1, 0.91] {
        let v = view(px - (px + 15.) * z, py - (py + 42.) * z, z);
        let ahead = predicted_zoom(prev, v, W, H).unwrap();
        let step = (ahead.scale / motion_view(v, W, H).scale).log2() * 3.;
        assert!((step - (z - 1.).signum()).abs() < 0.001);
        assert!(((px - ahead.x) / ahead.scale - (px + 15.)).abs() < 0.001);
        assert!(((py - ahead.y) / ahead.scale - (py + 42.)).abs() < 0.001);
    }
    for z in [0., 0.25, 1., 1.001, 3., f32::NAN] {
        assert!(predicted_zoom(prev, view(12., 30., z), W, H).is_none());
    }
    assert!(predicted_zoom(prev, view(0., 0., 1.1), W + 1., H).is_none());
    assert!(predicted_zoom([0.; 6], view(0., 0., 1.1), W, H).is_none());
}

#[test]
fn late_zoom_samples_do_not_start_a_speculative_level() {
    let canvas = board(51);
    let node = node();
    for late in [false, true] {
        let mut cache = CanvasCache::default();
        let (w, h) = (128., 100.);
        let start = view(0., 0., 1.);
        let target = view(4., 4., 0.91);
        cache
            .get_tiles(node, &canvas, start, w, h, 1., false, 0, &mut Vec::new())
            .unwrap();
        let p = cache.pyramids.get_mut(&node).unwrap();
        // Pin the prior sample on either side of the deadline, including
        // when the host preempts this test between the two calls.
        p.zoom.1 = if late {
            Instant::now() - EXACT_AFTER
        } else {
            Instant::now() + Duration::from_secs(30)
        };
        let next = predicted_zoom(p.viewport, target, w, h).unwrap();
        cache
            .get_tiles(node, &canvas, target, w, h, 1., false, 1, &mut Vec::new())
            .unwrap();
        let p = &cache.pyramids[&node];
        assert_eq!(p.levels.iter().any(|l| l.view.scale == next.scale), !late);
        assert!(
            p.tasks
                .keys()
                .filter(|k| k.0 == next.scale.to_bits())
                .count()
                <= 6
        );
    }
}

#[test]
fn shrinking_raster_covers_only_its_part_of_the_cell() {
    let mut cache = CanvasCache::default();
    let node = node();
    let canvas = board(80);
    let initial = view(0., 0., 1.);
    cache.begin_tiles(node, &canvas, initial, 1., None);
    let p = cache.pyramids.get_mut(&node).unwrap();
    p.stand_in = Some(StandIn {
        view: initial,
        region: [0, 0, 200, 200],
        id: 42,
    });
    p.textured.insert(42, 0);
    let mut out = Vec::new();
    let cell = [0., 0., 256., 256.];
    let v = view(25., 50., 0.5);
    assert!(p.stand_in_over(v, 1., cell).is_none());
    let gaps = p.fill_gaps(v, 1., cell, &[], 1, &mut out);
    assert_eq!(out.len(), 1);
    assert_eq!(out[0].1.rect, [25., 50., 100., 100.]);
    assert_eq!(out[0].0.id, 42);
    assert_eq!(
        gaps.iter()
            .map(|[l, t, r, b]| (r - l) * (b - t))
            .sum::<f32>(),
        256. * 256. - 10000.
    );
    p.textured.clear();
    assert_eq!(p.fill_gaps(v, 1., cell, &[], 1, &mut out), vec![cell]);
}
