//! COLR v1 的平台补充光栅：Swash 不支持该格式时，向 Android Skia 请求单字形 RGBA。
#![cfg(target_os = "android")]

use jni::objects::{Global, JByteArray, JClass, JStaticMethodID, Reference};
use jni::signature::ReturnType;
use jni::{JavaVM, jni_sig, jni_str};
use std::sync::OnceLock;

static JAVA_VM: OnceLock<JavaVM> = OnceLock::new();

/// 类全局引用 + 方法 ID 缓存：每字形按名查找（FindClass+GetStaticMethodID）
/// 在图集重建时千级放大。Global 保活类，防类卸载使 method ID 失效。
static COLR_METHOD: OnceLock<Option<(Global<JClass<'static>>, JStaticMethodID)>> = OnceLock::new();

/// 缓存 `JNI_OnLoad` 收到的 VM；后续补充光栅可在渲染线程附着。
pub(crate) fn initialize_java_vm(vm: *mut std::ffi::c_void) {
    // SAFETY: 该指针由 JVM 在 JNI_OnLoad 时传入，进程生命周期内有效。
    crate::render::font::install_colr_v1_rasterizer(rasterize_colr_glyph);
    let vm = unsafe { JavaVM::from_raw(vm.cast()) };
    let _ = JAVA_VM.set(vm);
}

/// 以平台 Skia 光栅化一个 COLR v1 字形。
pub(crate) fn rasterize_colr_glyph(
    font_path: &str,
    face_index: u32,
    code_point: char,
    raster_size: f32,
) -> Option<swash::scale::image::Image> {
    let result: jni::errors::Result<Option<swash::scale::image::Image>> =
        JAVA_VM.get()?.attach_current_thread(|env| {
            let outcome = (|| -> jni::errors::Result<Option<swash::scale::image::Image>> {
                let path = env.new_string(font_path)?;
                let cached = COLR_METHOD.get_or_init(|| {
                    let class = env
                        .find_class(jni_str!("terminal/emulator/bridge/NativeBridge"))
                        .ok()?;
                    let method_id = env
                        .get_static_method_id(
                            &class,
                            jni_str!("rasterizeColrGlyph"),
                            jni_sig!("(Ljava/lang/String;IIF)[B"),
                        )
                        .ok()?;
                    let global = env.new_global_ref(class).ok()?;
                    Some((global, method_id))
                });
                let Some((class, method_id)) = cached else {
                    log::error!("COLR v1: NativeBridge.rasterizeColrGlyph lookup failed");
                    return Ok(None);
                };
                let arguments = [
                    jni::sys::jvalue { l: path.as_raw() },
                    jni::sys::jvalue {
                        i: face_index as jni::sys::jint,
                    },
                    jni::sys::jvalue {
                        i: code_point as jni::sys::jint,
                    },
                    jni::sys::jvalue { f: raster_size },
                ];
                // SAFETY: 类与方法 ID 首次查找时已按同一签名验证，参数类型与签名一致。
                let result = unsafe {
                    env.call_static_method_unchecked(
                        class,
                        *method_id,
                        ReturnType::Array,
                        &arguments,
                    )?
                };
                let object = result.l()?;
                // Java 侧返回 null 是预期回退（字体不可加载/字形为空），静默跳过。
                if object.is_null() {
                    return Ok(None);
                }
                // SAFETY: 方法签名声明返回 byte[]，对象来自当前 JNI 帧，随后立即复制出字节。
                let array = unsafe { JByteArray::from_raw(env, object.into_raw()) };
                let packed = env.convert_byte_array(&array)?;
                Ok(decode_packed_glyph(packed))
            })();
            if env.exception_check() {
                // 异常必须在本线程回到后续 JNI 调用之前清掉，否则 CheckJNI 会 abort。
                if let Err(error) = env.exception_catch() {
                    log::error!("COLR v1 Java callback threw: {error}");
                }
                if env.exception_check() {
                    env.exception_clear();
                }
                return Ok(None);
            }
            outcome
        });
    match result {
        Ok(image) => image,
        Err(error) => {
            log::error!("COLR v1 platform rasterization failed: {error}");
            None
        }
    }
}

fn decode_packed_glyph(packed: Vec<u8>) -> Option<swash::scale::image::Image> {
    const HEADER_BYTES: usize = 16;
    if packed.len() < HEADER_BYTES {
        log::error!("COLR v1 packed glyph is shorter than its header");
        return None;
    }
    let integer = |offset: usize| {
        i32::from_le_bytes(packed[offset..offset + 4].try_into().expect("四字节头字段"))
    };
    let width = integer(0);
    let height = integer(4);
    let left = integer(8);
    let top = integer(12);
    if width <= 0 || height <= 0 {
        return None;
    }
    // 尺寸来自跨语言载荷：受检乘法，溢出时明确拒绝而不是回绕成一个
    // 看似合理的长度（回绕后长度校验可能通过，随后按错误的尺寸读像素）。
    let Some(pixel_bytes) = (width as usize)
        .checked_mul(height as usize)
        .and_then(|pixels| pixels.checked_mul(4))
    else {
        log::error!("COLR v1 packed glyph dimensions overflow: {width}x{height}");
        return None;
    };
    if packed.len() - HEADER_BYTES != pixel_bytes {
        log::error!(
            "COLR v1 packed glyph length mismatch: {} != {pixel_bytes}",
            packed.len() - HEADER_BYTES
        );
        return None;
    }
    Some(swash::scale::image::Image {
        source: swash::scale::Source::ColorBitmap(swash::scale::StrikeWith::BestFit),
        content: swash::scale::image::Content::Color,
        placement: swash::zeno::Placement {
            left,
            top,
            width: width as u32,
            height: height as u32,
        },
        data: packed[HEADER_BYTES..].to_vec(),
    })
}
