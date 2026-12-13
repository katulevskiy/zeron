            // Look ahead only when foreground work is nearly complete.
            // This queue follows visible tiles across all canvases and
            // has no dedicated memory pool. A reversal drops queued work.
            if let Some(next) = forecast.filter(|_| preview && visible < 6 && p.bytes < TILE_BUDGET) {
                let existing = p.levels.iter().position(|l| l.view.scale == next.scale);
                if existing.is_some() || p.levels.len() < MAX_LEVELS {
                    let idx = existing.unwrap_or_else(|| {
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
                    let (_, ahead, _) = visible_cells(future.painted, offset, size);
                    for cell in ahead.iter().take(6) {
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
                        wanted.push(task.clone());
                    }
                }
            }
