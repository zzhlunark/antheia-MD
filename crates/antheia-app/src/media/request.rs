//! 可见媒体的按需请求：本地 / 远程图片、公式与图表的后台渲染调度。

use super::*;

impl Editor {
    /// 为可见块请求媒体。返回值表示本帧是否新增/变更了 `entries`
    /// （缓存命中的块会立刻拿到尺寸）—— 调用方据此决定要不要再同步一次
    /// 高度，避免每帧把同一份高度表重复算两遍。
    pub fn request_visible_media(&mut self, owners: &[usize], cx: &mut Context<Self>) -> bool {
        if self.view_mode == ViewMode::Source {
            return false;
        }
        let mut entries_changed = false;
        let color = self.theme.text;
        let epoch = self.document_epoch;
        let revision = self.doc.revision();
        for &owner in owners {
            let Some(block) = self.doc.block_doc().blocks.get(owner) else {
                continue;
            };
            let base = self
                .path
                .as_ref()
                .and_then(|p| p.parent())
                .unwrap_or(std::path::Path::new("."));
            let source = block_source(block, &self.doc.source_range(block.src.clone()), base);
            let Some(source) = source else {
                continue;
            };
            let key = Key {
                source,
                width: self.content_width.ceil().clamp(1.0, MAX_SIDE as f32) as u32,
                font_size: self.theme.typography.body_size.to_bits(),
                color: [color.r, color.g, color.b],
                dark: self.theme.appearance == antheia_theme::Appearance::Dark,
            };
            if self
                .media
                .entries
                .get(&owner)
                .is_some_and(|entry| entry.key != key)
            {
                self.media.entries.remove(&owner);
                entries_changed = true;
            }
            if let Some(result) = self.media.cache.get(&key) {
                if let Ok(bitmap) = result {
                    if self.media.entries.get(&owner).is_none() {
                        self.media.entries.insert(
                            owner,
                            Entry {
                                key: key.clone(),
                                width: bitmap.width,
                                height: bitmap.height,
                            },
                        );
                        entries_changed = true;
                    }
                }
                continue;
            }
            // ── 远程图片：独立的在途集合 / 并发预算 / 负缓存 ──
            let Source::RemoteUrl(url) = &key.source else {
                local_request(self, key, epoch, revision, cx);
                continue;
            };
            let url = url.clone();
            if self
                .media
                .remote_failed
                .get(&url)
                .is_some_and(|t| t.elapsed() < REMOTE_RETRY_TTL)
            {
                continue;
            }
            if self.media.remote_fetching.contains(&url)
                || self.media.remote_fetching.len() >= REMOTE_MAX_FETCHING
            {
                continue;
            }
            // 字节层命中就不用走网络，只重解码（窗口缩放改宽度后的常态）。
            let cached_bytes = self.media.remote_bytes.peek(&url).cloned();
            self.media.remote_fetching.insert(url.clone());
            let task_key = key.clone();
            let width = key.width;
            // 句柄必须 **detach**：gpui 的 Task 被 drop 是**取消**不是分离
            // （async_task 的语义），不 detach 的话下载活不过这一帧。
            // 在途判定靠 `remote_fetching`，收尾靠完成回调里的 remove；
            // 不能塞进 `requests` —— 那个表会随 generation 清空，清空
            // 就是在途判定失效（并发重复下载）。
            cx.spawn(async move |this, cx| {
                let task_url = url.clone();
                let result = cx
                    .background_executor()
                    .spawn(async move {
                        std::panic::catch_unwind(move || {
                            let bytes = match cached_bytes {
                                Some(bytes) => bytes,
                                None => Arc::new(crate::http::fetch_image(&task_url)?),
                            };
                            let bitmap = decode_remote(&bytes, width)?;
                            Ok((bytes, bitmap))
                        })
                        .unwrap_or_else(|_| Err("Remote image fetch failed".to_string()))
                    })
                    .await;
                this.update(cx, |e, cx| {
                    e.media.remote_fetching.remove(&url);
                    match result {
                        Ok((bytes, bitmap)) => {
                            // 字节**无条件**入缓存：它按 URL 键、与文档无关，
                            // 没有过期可言。位图那一半才有 staleness 问题 ——
                            // 下载用了几秒、用户已经打字（revision 变了）时，
                            // 只丢位图这一半；下一帧重新请求会从 remote_bytes
                            // 解码（几 ms），**不再走网络**。
                            e.media.remember_remote_bytes(url, bytes);
                            if e.document_epoch != epoch || e.doc.revision() != revision {
                                return;
                            }
                            e.media.insert(task_key, Ok(bitmap));
                        }
                        Err(msg) => {
                            // 网络失败进 TTL 负缓存（失败当下也记，否则
                            // staleness return 会让每帧都重新发起请求）。
                            // 顺带清掉已过期的旧条目，防 URL 多了之后无限涨。
                            e.media
                                .remote_failed
                                .retain(|_, t| t.elapsed() < REMOTE_RETRY_TTL * 2);
                            e.media.remote_failed.insert(url, std::time::Instant::now());
                            let _ = msg;
                            if e.document_epoch != epoch || e.doc.revision() != revision {
                                return;
                            }
                        }
                    }
                    cx.notify();
                })
                .ok();
            })
            .detach();
        }
        entries_changed
    }
}

/// 本地媒体（数学/Mermaid/本地图片/SVG）的请求路径。
///
/// 与远程路径分开是因为生命周期不同：本地渲染毫秒级、受
/// 「revision 变了就丢」约束没有代价；远程下载要几秒，必须豁免
/// （见上面的完成回调）。并发预算也是分开的。
fn local_request(editor: &mut Editor, key: Key, epoch: u64, revision: u64, cx: &mut Context<Editor>) {
    if editor.media.requests.contains_key(&key) || editor.media.requests.len() >= 2 {
        return;
    }
    let task_key = key.clone();
    let task = cx.spawn(async move |this, cx| {
        gpui::Timer::after(std::time::Duration::from_millis(180)).await;
        let work_key = task_key.clone();
        let result = cx
            .background_executor()
            .spawn(async move {
                std::panic::catch_unwind(|| render(&work_key))
                    .unwrap_or_else(|_| Err("Media render failed".into()))
            })
            .await;
        this.update(cx, |e, cx| {
            e.media.requests.remove(&task_key);
            if e.document_epoch != epoch || e.doc.revision() != revision {
                return;
            }
            e.media.insert(task_key, result);
            cx.notify();
        })
        .ok();
    });
    editor.media.requests.insert(key, task);
}
