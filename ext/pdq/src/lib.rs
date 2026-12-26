use std::{
    any::Any,
    ffi::c_void,
    panic::{catch_unwind, resume_unwind, AssertUnwindSafe},
    path::{Path, PathBuf},
    ptr::null_mut,
};

use image::ImageReader;
use magnus::{
    function, gc::register_mark_object, prelude::*, rb_sys::protect, value::Lazy, Error,
    ExceptionClass, RModule, Ruby,
};
use pdqhash::generate_pdq;

static PDQ_ERROR: Lazy<ExceptionClass> = Lazy::new(|ruby| {
    let ex = ruby
        .class_object()
        .const_get::<_, RModule>("Pdq")
        .unwrap()
        .const_get("Error")
        .unwrap();
    // ensure `ex` is never garbage collected (e.g. if constant is
    // redefined) and also not moved under compacting GC.
    // ruby.gc_register_mark_object(ex);
    register_mark_object(ex);
    ex
});

/// Runs `func` with the GVL released, so other Ruby threads can run meanwhile.
///
/// `func` must not call into Ruby. The `Send` bounds help enforce that, as
/// Magnus' Ruby value types are not `Send`.
///
/// Returns `Err` if the thread was interrupted (`Thread#raise`, `Timeout`, ...).
/// `func` always runs to completion once started, so an interrupt is only
/// delivered after it finishes.
fn without_gvl<F, T>(func: F) -> Result<T, Error>
where
    F: FnOnce() -> T + Send,
    T: Send,
{
    struct Call<F, T> {
        func: Option<F>,
        result: Option<Result<T, Box<dyn Any + Send>>>,
    }

    unsafe extern "C" fn trampoline<F: FnOnce() -> T, T>(data: *mut c_void) -> *mut c_void {
        // SAFETY: `data` is the `Call` below, which outlives this call and is
        // not accessed by anything else until it returns.
        let call = unsafe { &mut *data.cast::<Call<F, T>>() };
        if let Some(func) = call.func.take() {
            // A panic must not unwind into Ruby's C frames.
            call.result = Some(catch_unwind(AssertUnwindSafe(func)));
        }
        null_mut()
    }

    let mut call = Call {
        func: Some(func),
        result: None,
    };
    let data: *mut c_void = (&raw mut call).cast();

    // Ruby checks for interrupts before and after calling `trampoline`, and
    // raises from there. `protect` turns that into an `Err`, rather than a
    // longjmp past our frames that would leak whatever they own.
    protect(|| {
        // SAFETY: `trampoline` matches the type of `data` and never unwinds.
        unsafe {
            rb_sys::rb_thread_call_without_gvl(Some(trampoline::<F, T>), data, None, null_mut());
        }
        rb_sys::Qnil.into()
    })?;

    match call.result.expect("function was not called") {
        Ok(value) => Ok(value),
        // Carry on panicking now we have the GVL, Magnus handles it from here.
        Err(panic) => resume_unwind(panic),
    }
}

/// Runs without the GVL, so must not call into Ruby.
fn hash_file(path: &Path) -> Result<(String, f32), String> {
    let img = ImageReader::open(path)
        // Trust the file's contents over its extension, which may be wrong or
        // missing. The extension is still used if the contents aren't recognised.
        .and_then(|reader| reader.with_guessed_format())
        .map_err(|e| format!("Failed to open image: {e}"))?
        .decode()
        .map_err(|e| format!("Failed to decode image: {e}"))?;

    let (hash, quality) = generate_pdq(&img).ok_or("Failed to generate PDQ hash")?;

    Ok((hex::encode(hash), quality))
}

fn pdq_hash(ruby: &Ruby, image_path: PathBuf) -> Result<(String, f32), Error> {
    without_gvl(|| hash_file(&image_path))?
        .map_err(|message| Error::new(ruby.get_inner(&PDQ_ERROR), message))
}

#[magnus::init]
fn init(ruby: &Ruby) -> Result<(), Error> {
    let module = ruby.define_module("Pdq")?;
    module.define_singleton_method("pdq_hash", function!(pdq_hash, 1))?;
    Ok(())
}
