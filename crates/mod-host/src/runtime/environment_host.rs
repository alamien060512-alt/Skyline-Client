//! The `environment` imports: local time, weather, lighting and fog, staged until the callback
//! succeeds.

use super::{State, cinnabar};
use anyhow::Result;

impl State {
    /// Only personal mods change the view: server-delivered parts publish no such output.
    fn view_authority(&self) -> Result<(), String> {
        if !self.grants.environment || self.presentation_epoch.is_some() {
            return Err("environment capability denied".into());
        }
        Ok(())
    }
}

impl cinnabar::extension::environment::Host for State {
    /// Stages presentation weather under the same authority and budget as visual time.
    fn set_weather_override(
        &mut self,
        value: Option<cinnabar::extension::environment::Weather>,
    ) -> Result<Result<(), String>> {
        self.environment.write()?;
        if self.exclusive.environment {
            return Ok(Err(self.exclusive.refuse()));
        }
        if !self.grants.environment {
            return Ok(Err("environment capability denied".into()));
        }
        self.environment.pending_weather = Some(value);
        Ok(Ok(()))
    }

    fn set_fullbright(&mut self, enabled: bool) -> Result<Result<(), String>> {
        self.environment.write()?;
        if !self.grants.fullbright {
            return Ok(Err("fullbright capability denied".into()));
        }
        self.environment.pending_fullbright = Some(enabled);
        Ok(Ok(()))
    }

    /// Stages fog suppression under the environment grant and the shared import budget.
    ///
    /// Suppression is a set the loaded mods combine, so it takes no part in the exclusive
    /// ownership that time and weather use.
    fn set_fog_suppression(
        &mut self,
        mediums: cinnabar::extension::environment::FogMediums,
    ) -> Result<Result<(), String>> {
        self.environment.write()?;
        if !self.grants.environment {
            return Ok(Err("environment capability denied".into()));
        }
        self.environment.stage_fog_suppression(mediums);
        Ok(Ok(()))
    }

    fn set_particle_density(&mut self, scale: Option<f32>) -> Result<Result<(), String>> {
        self.environment.write()?;
        if let Err(denied) = self.view_authority() {
            return Ok(Err(denied));
        }
        if scale.is_some_and(|scale| !(0.0..=mod_api::MAX_PARTICLE_DENSITY).contains(&scale)) {
            return Ok(Err("particle density is out of range".into()));
        }
        self.environment.staged_view().particle_density = scale;
        Ok(Ok(()))
    }

    fn set_sky_tint(
        &mut self,
        tint: Option<cinnabar::extension::environment::SkyTint>,
    ) -> Result<Result<(), String>> {
        self.environment.write()?;
        if let Err(denied) = self.view_authority() {
            return Ok(Err(denied));
        }
        let tint = tint.map(|tint| [tint.r, tint.g, tint.b, tint.strength]);
        if tint.is_some_and(|tint| tint.iter().any(|part| !(0.0..=1.0).contains(part))) {
            return Ok(Err("sky tint is out of range".into()));
        }
        self.environment.staged_view().sky_tint = tint;
        Ok(Ok(()))
    }

    fn set_block_outline(&mut self, visible: bool) -> Result<Result<(), String>> {
        self.environment.write()?;
        if let Err(denied) = self.view_authority() {
            return Ok(Err(denied));
        }
        self.environment.staged_view().hide_block_outline = !visible;
        Ok(Ok(()))
    }

    /// Stages a fixed visual clock only with explicit authority and a valid tick.
    fn set_time_override(&mut self, ticks: Option<u32>) -> Result<Result<(), String>> {
        self.environment.write()?;
        if self.exclusive.environment {
            return Ok(Err(self.exclusive.refuse()));
        }
        if !self.grants.environment {
            return Ok(Err("environment capability denied".into()));
        }
        if ticks.is_some_and(|tick| tick >= mod_api::BEDROCK_DAY_TICKS) {
            return Ok(Err("time override must be within one Bedrock day".into()));
        }
        self.environment.pending_time = Some(ticks);
        Ok(Ok(()))
    }
}
