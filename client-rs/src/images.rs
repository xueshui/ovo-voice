use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

use crossbeam_channel::{unbounded, Sender};
use egui::{ColorImage, TextureHandle, TextureOptions};

use crate::events::AppEvent;
use crate::settings::Settings;

pub struct ImageJob {
    pub key: String,
    pub url: String,
}

pub fn start_worker(ev: Sender<AppEvent>) -> Sender<ImageJob> {
    let (tx, rx) = unbounded::<ImageJob>();
    std::thread::Builder::new()
        .name("ovo-images".into())
        .spawn(move || {
            while let Ok(job) = rx.recv() {
                let data = load_or_fetch(&job.url);
                let _ = ev.send(AppEvent::ImageReady {
                    key: job.key,
                    data: data.unwrap_or_default(),
                });
            }
        })
        .ok();
    tx
}

fn hash_url(url: &str) -> u64 {
    let mut hash = 0xcbf29ce484222325u64;
    for byte in url.as_bytes() {
        hash ^= *byte as u64;
        hash = hash.wrapping_mul(0x100000001b3);
    }
    hash
}

fn cache_path(url: &str) -> PathBuf {
    Settings::cache_dir()
        .join("img")
        .join(format!("{:016x}.img", hash_url(url)))
}

fn load_or_fetch(url: &str) -> Option<Vec<u8>> {
    if url.is_empty() {
        return None;
    }
    let path = cache_path(url);
    if let Ok(data) = std::fs::read(&path) {
        if !data.is_empty() {
            return Some(data);
        }
    }
    match crate::http::fetch(url) {
        Ok(data) => {
            let _ = std::fs::create_dir_all(path.parent().unwrap_or(&path));
            let _ = std::fs::write(&path, &data);
            Some(data)
        }
        Err(_) => None,
    }
}

pub struct ImageStore {
    textures: HashMap<String, TextureHandle>,
    /// 每个实体的上一张成功纹理：新图未就绪时继续显示旧图，避免头像闪白/闪灰
    last_good: HashMap<String, (String, TextureHandle)>,
    pending: HashSet<String>,
    failed: HashSet<String>,
}

impl Default for ImageStore {
    fn default() -> Self {
        Self {
            textures: HashMap::new(),
            last_good: HashMap::new(),
            pending: HashSet::new(),
            failed: HashSet::new(),
        }
    }
}

impl ImageStore {
    /// 按实体（用户/房间）取纹理：若新 URL 尚未加载完成，沿用该实体上一张已加载的纹理。
    pub fn texture_for(
        &mut self,
        ctx: &egui::Context,
        entity: &str,
        url: &str,
        jobs: &Sender<ImageJob>,
    ) -> Option<TextureHandle> {
        if entity.is_empty() || url.is_empty() {
            return self.last_good.get(entity).map(|(_, handle)| handle.clone());
        }
        if let Some(handle) = self.textures.get(url) {
            let handle = handle.clone();
            self.last_good
                .insert(entity.to_string(), (url.to_string(), handle.clone()));
            return Some(handle);
        }
        if !self.pending.contains(url) && !self.failed.contains(url) {
            self.pending.insert(url.to_string());
            let _ = jobs.send(ImageJob {
                key: url.to_string(),
                url: url.to_string(),
            });
            // 提前触发一次重绘，避免等待下一次输入事件
            ctx.request_repaint_after(std::time::Duration::from_millis(80));
        }
        // 新图未就绪时沿用旧纹理，保证说话高亮等状态变化不导致头像闪烁
        self.last_good
            .get(entity)
            .map(|(_, handle)| handle.clone())
    }

    pub fn texture(
        &mut self,
        ctx: &egui::Context,
        key: &str,
        url: &str,
        jobs: &Sender<ImageJob>,
    ) -> Option<TextureHandle> {
        if key.is_empty() || url.is_empty() {
            return None;
        }
        if let Some(handle) = self.textures.get(key) {
            return Some(handle.clone());
        }
        if !self.pending.contains(key) && !self.failed.contains(key) {
            self.pending.insert(key.to_string());
            let _ = jobs.send(ImageJob {
                key: key.to_string(),
                url: url.to_string(),
            });
            // 提前触发一次重绘，避免等待下一次输入事件
            ctx.request_repaint_after(std::time::Duration::from_millis(80));
        }
        None
    }

    pub fn insert(&mut self, ctx: &egui::Context, key: &str, data: Vec<u8>) {
        self.pending.remove(key);
        if data.is_empty() {
            self.failed.insert(key.to_string());
            return;
        }
        match image::load_from_memory(&data) {
            Ok(img) => {
                let rgba = img.to_rgba8();
                let size = [rgba.width() as usize, rgba.height() as usize];
                let color = ColorImage::from_rgba_unmultiplied(size, rgba.as_raw());
                let handle = ctx.load_texture(key.to_string(), color, TextureOptions::LINEAR);
                self.textures.insert(key.to_string(), handle);
                self.failed.remove(key);
            }
            Err(_) => {
                self.failed.insert(key.to_string());
            }
        }
    }

    pub fn retry_failed(&mut self) {
        self.failed.clear();
    }
}

pub fn hint_upload_worker(
    ev: Sender<AppEvent>,
    base: String,
    client_id: String,
    path: String,
    local_path: String,
    size: u32,
) {
    std::thread::spawn(move || {
        let result = crate::http::upload_image(&base, &path, &client_id, &local_path, size);
        match result {
            Ok(body) => {
                let message = if body.trim().is_empty() {
                    "上传成功".to_string()
                } else {
                    body
                };
                let _ = ev.send(AppEvent::UploadDone {
                    ok: true,
                    message,
                });
            }
            Err(err) => {
                let _ = ev.send(AppEvent::UploadDone { ok: false, message: err });
            }
        }
    });
}

