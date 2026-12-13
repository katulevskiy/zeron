// Adjacent wheel and pinch steps share worker jobs. Rendering one of these
// levels never changes the actual camera or the coordinates used for picking.
const EXACT_AFTER: Duration = Duration::from_millis(25);

fn motion_view(camera: View, width: f32, height: f32) -> View {
    // Three levels per octave. Sample slightly above display density so
    // the GPU mostly downsamples as a zoom-in progresses.
    let z = (camera.scale.log2() * 3. + 0.12).ceil() / 3.;
    let lod = z.exp2();
    let k = lod / camera.scale;
    let center = |size: f32, offset: f32| (offset - size * 0.5) * k + size * 0.5;
    let x = center(width, camera.x);
    let y = center(height, camera.y);
    if !(1. ..=1.31).contains(&k) || !x.is_finite() || !y.is_finite() {
        return camera;
    }
    View { x, y, scale: lod }
}

// Middle-first order is shared between presentation and the temporary
// higher-density work grid. Clamp both to the same per-axis tile limit.
fn visible_cells(
    painted: [i32; 4],
    shift: [i32; 2],
    size: [i32; 2],
) -> (
    [i32; 4],
    Vec<(i32, i32)>,
    impl Fn(&(i32, i32)) -> f32 + use<>,
) {
    let seen = [-shift[0], -shift[1], size[0] - shift[0], size[1] - shift[1]];
    let mx = seen[0] + size[0] / 2;
    let my = seen[1] + size[1] / 2;
    let half = MAX_SPAN * TILE / 2;
    let shows = intersect(
        intersect(seen, painted),
        [mx - half, my - half, mx + half, my + half],
    );
    let mut cells = Vec::new();
    if !is_empty(shows) {
        for j in div_floor(shows[1], TILE)..div_ceil(shows[3], TILE) {
            for i in div_floor(shows[0], TILE)..div_ceil(shows[2], TILE) {
                cells.push((i, j));
            }
        }
    }
    let distance = move |&(i, j): &(i32, i32)| {
        let x = (i * TILE + TILE / 2) as f32 - mx as f32;
        let y = (j * TILE + TILE / 2) as f32 - my as f32;
        x * x + y * y
    };
    cells.sort_by(|a, b| distance(a).total_cmp(&distance(b)));
    (shows, cells, distance)
}

// Visible pieces of a partially resident tile level need not cover the
// whole target cell. Cut out exactly what was drawn so a translucent
// background is never composited twice.
fn remainder(src: [f32; 4], painted: Placement, scale: f32, holes: &mut Vec<[f32; 4]>) {
    let [x, y, w, h] = painted.rect;
    let [l, t, r, b] = src;
    let x0 = (x * scale).clamp(l, r);
    let y0 = (y * scale).clamp(t, b);
    let x1 = ((x + w) * scale).clamp(x0, r);
    let y1 = ((y + h) * scale).clamp(y0, b);
    for rect in [
        [l, t, r, y0],
        [l, y1, r, b],
        [l, y0, x0, y1],
        [x1, y0, r, y1],
    ] {
        if rect[2] - rect[0] > 0.001 && rect[3] - rect[1] > 0.001 {
            holes.push(rect);
        }
    }
}

// At a screen edge even a single missing neighbour used to
// discard the rest of a cell. Keep every already-resident
// piece, then try the next density for the uncovered strips.
impl Pyramid {
    fn fill_gaps(
        &mut self,
        view: View,
        scale: f32,
        c: [f32; 4],
        others: &[usize],
        clock: u64,
        out: &mut Vec<(Raster, Placement)>,
        fresh: &mut usize,
        most: usize,
    ) -> Vec<[f32; 4]> {
        let mut holes = vec![c];
        let mut next = Vec::new();
        for &at in others {
            let level = &mut self.levels[at];
            let k = view.scale / level.view.scale;
            let ox = (view.x - level.view.x * k) * scale;
            let oy = (view.y - level.view.y * k) * scale;
            let r = intersect(
                [
                    ((c[0] - ox) / k).floor() as i32,
                    ((c[1] - oy) / k).floor() as i32,
                    ((c[2] - ox) / k).ceil() as i32,
                    ((c[3] - oy) / k).ceil() as i32,
                ],
                level.painted,
            );
            if is_empty(r) {
                continue;
            }
            for j in div_floor(r[1], TILE)..div_ceil(r[3], TILE) {
                for i in div_floor(r[0], TILE)..div_ceil(r[2], TILE) {
                    let Some(tile) = level.tiles.get_mut(&(i, j)) else {
                        continue;
                    };
                    let id = tile.image.id();
                    if !self.textured.contains_key(&id) && *fresh >= most {
                        continue;
                    }
                    for hole in holes.drain(..) {
                        if let Some(place) =
                            scaled_part(region((i, j)), level.view, view, scale, hole)
                        {
                            if self.textured.insert(id, 0).is_none() {
                                *fresh += 1;
                            }
                            self.shown.push(id);
                            tile.used = clock;
                            level.used = clock;
                            out.push((
                                Raster {
                                    id,
                                    pixels: Some(tile.image.clone()),
                                },
                                place,
                            ));
                            remainder(hole, place, scale, &mut next);
                        } else {
                            next.push(hole);
                        }
                    }
                    std::mem::swap(&mut holes, &mut next);
                }
            }
            if holes.is_empty() {
                break;
            }
        }
        // A shrinking stand-in often only intersects part of a cell.
        // Preserve those pixels while the next level and backdrop load.
        if !holes.is_empty()
            && let Some(s) = self.stand_in
            && self.textured.contains_key(&s.id)
        {
            for hole in holes.drain(..) {
                if let Some(place) = scaled_part(s.region, s.view, view, scale, hole) {
                    self.shown.push(s.id);
                    out.push((
                        Raster {
                            id: s.id,
                            pixels: None,
                        },
                        place,
                    ));
                    remainder(hole, place, scale, &mut next);
                } else {
                    next.push(hole);
                }
            }
            std::mem::swap(&mut holes, &mut next);
        }
        holes
    }
}

// Predict one adjacent density, preserving the stationary point of the
// gesture. Stop at a direction change instead of continuing down an old path.
fn predicted_zoom(previous: [f32; 6], camera: View, width: f32, height: f32) -> Option<View> {
    let [w, h, _, x, y, z] = previous;
    if w != width || h != height || z <= 0. {
        return None;
    }
    let ratio = camera.scale / z;
    if !(0.66..=1.5).contains(&ratio) || (ratio - 1.).abs() < 0.002 {
        return None;
    }
    let delta = (ratio - 1.).signum();
    let target = (((camera.scale.log2() * 3. + 0.12).ceil() + delta) / 3.).exp2();
    let forecast = |a: f32, b: f32, side: f32| {
        let pivot = ((b - ratio * a) / (1. - ratio)).clamp(0., side);
        pivot + (b - pivot) * (target / camera.scale)
    };
    let x = forecast(x, camera.x, width);
    let y = forecast(y, camera.y, height);
    if !x.is_finite() || !y.is_finite() || !target.is_finite() || target <= 0. {
        return None;
    }
    Some(View {
        x,
        y,
        scale: target,
    })
}
