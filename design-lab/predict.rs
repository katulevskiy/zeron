            // Reserve one focal tile during a fast zoom in. The rest
            // of this queue follows visible tiles across all canvases and
            // has no dedicated memory pool. A reversal drops queued work.
            let rapid = camera.scale > previous[5] * 1.035;
            if let Some(next) = forecast.filter(|_| preview && (visible < 6 || rapid) && p.bytes < TILE_BUDGET) {
                let existing = p.levels.iter().position(|l| l.view.scale == next.scale);
                if existing.is_some() || p.levels.len() < MAX_LEVELS {
                    let idx = existing.unwrap_or_else(|| {
                        let next = grid_view(next, scale);
                        p.levels.push(Level {
                            view: next,
                            painted: device_bounds(p.bounds, next, scale),
                            tiles: HashMap::new(),
                            used: 0,
                        });
                        p.levels.len() - 1
                    });
                    let future = &p.levels[idx];
                    let offset = [
                        super::whole((next.x - future.view.x) * scale),
                        super::whole((next.y - future.view.y) * scale),
                    ];
                    let (_, mut ahead, _) = visible_cells(future.painted, offset, size);
                    if rapid {
                        let k = next.scale / camera.scale;
                        let pivot = |a: f32, b: f32| (b - k*a)*scale/(1.-k);
                        let x = pivot(camera.x,next.x) - offset[0] as f32;
                        let y = pivot(camera.y,next.y) - offset[1] as f32;
                        let dist = |(i,j): &(i32,i32)| {
                            let dx = (*i as f32+0.5)*TILE as f32 - x;
                            let dy = (*j as f32+0.5)*TILE as f32 - y;
                            dx*dx+dy*dy
                        };
                        ahead.sort_unstable_by(|a,b|dist(a).total_cmp(&dist(b)));
                    }
                    let mut promoted = false;
                    for cell in ahead.iter().take(6) {
                        if promoted && visible >= 6 {break;}
                        let key = (future.view.scale.to_bits(), cell.0, cell.1);
                        if future.tiles.contains_key(cell) || p.failed.contains(&key) { continue; }
                        let task = p.tasks.entry(key).or_insert_with(|| Arc::new(Task {
                            key,
                            canvas: canvas.clone(),
                            view: future.view,
                            scale,
                            region: region(*cell),
                            fonts: fonts.clone(),
                            claimed: AtomicBool::new(false),
                            done: AtomicBool::new(false),
                            cancel: Arc::default(),
                            landed: p.landed.clone(),
                        }));
                        if rapid && !promoted {
                            wanted.insert(visible.min(2), task.clone());
                            visible += 1;
                            promoted = true;
                        } else if visible < 6 {
                            wanted.push(task.clone());
                        } else { break; }
                    }
                }
            }
