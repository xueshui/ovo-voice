use std::io::Read;
use std::time::Duration;

use image::codecs::jpeg::JpegEncoder;
use image::imageops::FilterType;

/// 把本地 PNG/JPG 居中裁切并压缩为指定尺寸的 JPG。
pub fn compress_square(path: &str, size: u32) -> Result<Vec<u8>, String> {
    let img = image::open(path).map_err(|err| format!("读取图片失败：{err}"))?;
    let width = img.width();
    let height = img.height();
    if width == 0 || height == 0 {
        return Err("图片尺寸无效".to_string());
    }
    let side = width.min(height);
    let x = (width - side) / 2;
    let y = (height - side) / 2;
    let cropped = img.crop_imm(x, y, side, side);
    let resized = cropped.resize_exact(size, size, FilterType::Lanczos3).to_rgb8();
    let mut out = Vec::new();
    let mut encoder = JpegEncoder::new_with_quality(&mut out, 86);
    encoder
        .encode(resized.as_raw(), size, size, image::ExtendedColorType::Rgb8)
        .map_err(|err| format!("压缩图片失败：{err}"))?;
    Ok(out)
}

fn agent() -> ureq::Agent {
    ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(6))
        .timeout_read(Duration::from_secs(12))
        .timeout_write(Duration::from_secs(12))
        .build()
}

pub fn fetch(url: &str) -> Result<Vec<u8>, String> {
    let response = agent()
        .get(url)
        .call()
        .map_err(|err| format!("下载失败：{err}"))?;
    let mut reader = response.into_reader();
    let mut buffer = Vec::new();
    reader
        .read_to_end(&mut buffer)
        .map_err(|err| format!("读取失败：{err}"))?;
    if buffer.is_empty() {
        return Err("下载内容为空".to_string());
    }
    Ok(buffer)
}

fn percent_encode(value: &str) -> String {
    let mut out = String::new();
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

/// 上传头像或房间头图；服务端会再次裁切压缩并返回新的资源键。
pub fn upload_image(
    base: &str,
    path: &str,
    client_id: &str,
    local_path: &str,
    size: u32,
) -> Result<String, String> {
    let data = compress_square(local_path, size)?;
    let boundary = format!("----ovo{:016x}", rand::random::<u64>());
    let mut body = Vec::new();
    body.extend_from_slice(
        format!(
            "--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"upload.jpg\"\r\nContent-Type: image/jpeg\r\n\r\n"
        )
        .as_bytes(),
    );
    body.extend_from_slice(&data);
    body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
    let url = format!("{base}{path}?clientId={}", percent_encode(client_id));
    let response = agent()
        .post(&url)
        .set(
            "Content-Type",
            &format!("multipart/form-data; boundary={boundary}"),
        )
        .send_bytes(&body)
        .map_err(|err| format!("上传失败：{err}"))?;
    let mut text = String::new();
    response
        .into_reader()
        .read_to_string(&mut text)
        .map_err(|err| format!("读取响应失败：{err}"))?;
    Ok(text)
}
