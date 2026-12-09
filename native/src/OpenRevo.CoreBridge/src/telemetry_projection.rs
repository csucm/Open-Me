//! Versioned handle-free pure entry. It never initializes the legacy ABI,
//! sensors, resident actor, hardware session or any OS/worker resource.
#[path = "../../../contracts/projection/generated/rust/telemetry_projection.g.rs"]
mod contract;

/// Caller supplies valid readable/writable allocations for the full advertised
/// intervals. Detectable range overflow/overlap is rejected; dangling pointers
/// and inaccessible allocations remain caller UB and are not caught by unwind.
#[no_mangle]
pub unsafe extern "C" fn or_native_project_telemetry_v1(
    input: *const u8, length: usize, output: *mut u8, capacity: usize,
) -> i32 {
    if input.is_null() || output.is_null() || length == 0 || length > contract::INPUT_MAX {
        return -1;
    }
    let Some(input_end) = (input as usize).checked_add(length) else { return -1; };
    let Some(output_end) = (output as usize).checked_add(capacity) else { return -1; };
    if capacity != 0 && (input as usize) < output_end && (output as usize) < input_end {
        return -1;
    }
    let result = std::panic::catch_unwind(|| {
        let bytes = std::slice::from_raw_parts(input, length);
        match contract::project(bytes) {
            Err(contract::Failure::Protocol) => -1,
            Err(contract::Failure::Internal) => -3,
            Ok(result) => {
                let result = result.as_bytes();
                if capacity < result.len() { return -2; }
                // Capacity is a caller interval, not an allocation request.
                std::ptr::copy_nonoverlapping(result.as_ptr(), output, result.len());
                result.len() as i32
            }
        }
    });
    result.unwrap_or(-3)
}
