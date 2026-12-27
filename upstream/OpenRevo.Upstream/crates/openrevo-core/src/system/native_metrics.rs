//! Compatibility names forwarding to the single read-only source authority.
pub use openrevo_readonly::native_metrics::{CpuReader,CpuSample,GpuFields,GpuSample};
pub struct GpuReader(openrevo_readonly::native_metrics::GpuReader);
impl Default for GpuReader {
    fn default() -> Self {
        Self(openrevo_readonly::native_metrics::GpuReader::with_presence_probe(crate::driver::gpu_bridge::is_nvidia_dgpu_available))
    }
}
impl GpuReader {
    pub fn read(&mut self, fields: GpuFields) -> GpuSample { self.0.read(fields) }
}
pub fn read_gpu() -> GpuSample {
    read_gpu_fields(GpuFields { temperature: true, utilization: true, clocks: true, memory: true, power: true, name: true })
}
pub fn read_gpu_fields(fields: GpuFields) -> GpuSample { GpuReader::default().read(fields) }
