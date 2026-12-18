use super::schema::ProfileError;
use crate::backend::{BackendError, GpuControlBackend, TuningLimits, TuningRequest, TuningState};

pub fn validate_tuning(request: TuningRequest, limits: TuningLimits) -> Result<(), ProfileError> {
    if limits.min_power_mw == 0 || limits.min_power_mw > limits.max_power_mw {
        return Err(ProfileError(
            "backend supplied invalid power bounds".to_owned(),
        ));
    }
    if request
        .power_limit_mw
        .is_some_and(|value| value < limits.min_power_mw || value > limits.max_power_mw)
    {
        return Err(ProfileError(
            "power limit is outside backend bounds".to_owned(),
        ));
    }
    if request
        .fan_pct
        .is_some_and(|value| value > limits.max_fan_pct || value > 100)
    {
        return Err(ProfileError(
            "fan percentage is outside backend bounds".to_owned(),
        ));
    }
    if request
        .sm_clock_mhz
        .is_some_and(|value| value == 0 || value > limits.max_sm_clock_mhz)
    {
        return Err(ProfileError(
            "SM clock is outside backend bounds".to_owned(),
        ));
    }
    if request
        .mem_clock_mhz
        .is_some_and(|value| value == 0 || value > limits.max_mem_clock_mhz)
    {
        return Err(ProfileError(
            "memory clock is outside backend bounds".to_owned(),
        ));
    }
    Ok(())
}

pub struct TuningRollback<'a, B: GpuControlBackend + ?Sized> {
    backend: &'a mut B,
    adapter_id: u32,
    original: TuningState,
    active: bool,
}

impl<'a, B: GpuControlBackend + ?Sized> TuningRollback<'a, B> {
    pub fn apply(
        backend: &'a mut B,
        adapter_id: u32,
        request: TuningRequest,
    ) -> Result<Self, BackendError> {
        let limits = backend.tuning_limits(adapter_id)?;
        validate_tuning(request, limits).map_err(|error| BackendError(error.0))?;
        let original = backend.tuning_state(adapter_id)?;
        let next = TuningState {
            power_limit_mw: request.power_limit_mw.unwrap_or(original.power_limit_mw),
            fan_pct: request.fan_pct.unwrap_or(original.fan_pct),
            sm_clock_mhz: request.sm_clock_mhz.unwrap_or(original.sm_clock_mhz),
            mem_clock_mhz: request.mem_clock_mhz.unwrap_or(original.mem_clock_mhz),
        };
        backend.set_tuning(adapter_id, next)?;
        Ok(Self {
            backend,
            adapter_id,
            original,
            active: true,
        })
    }

    pub fn rollback(mut self) -> Result<(), BackendError> {
        self.active = false;
        self.backend.set_tuning(self.adapter_id, self.original)
    }

    pub fn commit(mut self) {
        self.active = false;
    }
}

impl<B: GpuControlBackend + ?Sized> Drop for TuningRollback<'_, B> {
    fn drop(&mut self) {
        if self.active {
            let _ = self.backend.set_tuning(self.adapter_id, self.original);
        }
    }
}
