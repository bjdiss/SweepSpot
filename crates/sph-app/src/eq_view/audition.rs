//! Live EQ Before/After auditioning bridge between `EqController` and `sph_audio::AuditionPlayer`.

use std::cell::RefCell;
use std::rc::Rc;

use slint::{ComponentHandle, SharedString, Timer, TimerMode};
use sph_audio::{AuditionChain, AuditionPlayer, AuditionSignal};
use std::time::Duration;

use crate::{AppWindow, EqStudio};

use super::EqController;

pub(super) fn connect_audition_callbacks(ui: &AppWindow, ctrl: &Rc<RefCell<EqController>>) {
    let s = ui.global::<EqStudio>();
    {
        let weak = ui.as_weak();
        let ctrl = ctrl.clone();
        s.on_toggle_audition(move || {
            let Some(ui) = weak.upgrade() else { return };
            let mut c = ctrl.borrow_mut();
            toggle(&ui, &mut c);
        });
    }
    {
        let weak = ui.as_weak();
        let ctrl = ctrl.clone();
        s.on_audition_signal_changed(move |idx| {
            let Some(ui) = weak.upgrade() else { return };
            let mut c = ctrl.borrow_mut();
            set_signal(&ui, &mut c, idx);
        });
    }
}

pub(super) fn toggle(ui: &AppWindow, ctrl: &mut EqController) {
    if ctrl.audition.is_some() {
        stop(ui, ctrl);
        return;
    }
    let studio = ui.global::<EqStudio>();
    if studio.get_busy() {
        return;
    }
    let Some(res) = ctrl.result.as_ref() else {
        studio.set_status_kind(2);
        studio.set_status_text(SharedString::from("Optimize EQ first before auditioning."));
        return;
    };
    let (busy_audio, output_id, level_dbfs) = {
        let st = ctrl.shared.lock().unwrap();
        let busy_audio = st.busy || st.noise_playing || st.countdown.is_some();
        (busy_audio, st.settings.output_id.clone(), st.settings.level_dbfs)
    };
    if busy_audio {
        studio.set_status_kind(2);
        studio.set_status_text(SharedString::from("Finish the active measurement before auditioning EQ."));
        return;
    }

    let initial_chain = AuditionChain::from_eq_result(res, 48_000.0);
    // Audition slightly gentler than measurement sweeps for comfortable listening.
    let audition_level = (level_dbfs as f32 - 3.0).clamp(-36.0, -14.0);
    match AuditionPlayer::start(output_id.as_deref(), audition_level, ctrl.bypass, ctrl.audition_signal, initial_chain)
    {
        Ok((player, info)) => {
            if info.sample_rate != 48_000 {
                player.update_chain(AuditionChain::from_eq_result(res, info.sample_rate as f64));
            }
            let sig_name = match ctrl.audition_signal {
                AuditionSignal::PinkBass => "Bass 25–250 Hz",
                AuditionSignal::PinkFull => "Full pink noise",
            };
            let fallback_note = if info.used_default_fallback { " (default output)" } else { "" };
            let fir_note = if res.mimo_fir.is_some() { " · previews IIR filters/trims" } else { "" };
            let sr_khz = info.sample_rate as f64 / 1000.0;
            let sr_text = if (sr_khz - sr_khz.round()).abs() < 0.005 {
                format!("{:.0} kHz", sr_khz.round())
            } else {
                format!("{sr_khz:.1} kHz")
            };
            let label = format!("{} · {sr_text}{fallback_note}", info.device_name);
            let status = format!("Auditioning {sig_name} on {label}{fir_note} — press Space for Before/After.");
            ctrl.audition = Some(player);
            start_error_poll(ui, ctrl);
            studio.set_audition_playing(true);
            studio.set_audition_label(SharedString::from(label));
            studio.set_status_kind(1);
            studio.set_status_text(SharedString::from(status));
        }
        Err(err) => {
            studio.set_audition_playing(false);
            studio.set_audition_label(SharedString::from(""));
            studio.set_status_kind(3);
            studio.set_status_text(SharedString::from(format!("Could not start audition: {err}")));
        }
    }
}

pub(super) fn set_signal(ui: &AppWindow, ctrl: &mut EqController, idx: i32) {
    let sig = AuditionSignal::from_index(idx);
    ctrl.audition_signal = sig;
    let studio = ui.global::<EqStudio>();
    studio.set_audition_signal(sig as i32);
    if let Some(player) = &ctrl.audition {
        player.set_signal(sig);
    }
}

pub(super) fn sync_bypass(ctrl: &EqController) {
    if let Some(player) = &ctrl.audition {
        player.set_bypass(ctrl.bypass);
    }
}

pub(super) fn sync_chain(ctrl: &EqController) {
    let (Some(player), Some(res)) = (&ctrl.audition, &ctrl.result) else { return };
    player.update_chain(AuditionChain::from_eq_result(res, player.sample_rate() as f64));
    player.set_bypass(ctrl.bypass);
}

fn start_error_poll(ui: &AppWindow, ctrl: &mut EqController) {
    if let Some(prev) = ctrl.audition_timer.take() {
        prev.stop();
    }
    let weak = ui.as_weak();
    let timer = Timer::default();
    timer.start(TimerMode::Repeated, Duration::from_millis(250), move || {
        let Some(ui) = weak.upgrade() else { return };
        super::with_active(|ctrl_rc| {
            let Ok(mut ctrl) = ctrl_rc.try_borrow_mut() else { return };
            let err = ctrl.audition.as_ref().and_then(|p| p.error());
            if let Some(err) = err {
                stop(&ui, &mut ctrl);
                let studio = ui.global::<EqStudio>();
                studio.set_status_kind(3);
                studio.set_status_text(SharedString::from(format!("Audition stopped: {err}")));
            }
        });
    });
    ctrl.audition_timer = Some(timer);
}

pub(super) fn stop(ui: &AppWindow, ctrl: &mut EqController) {
    if let Some(timer) = ctrl.audition_timer.take() {
        timer.stop();
    }
    if ctrl.audition.take().is_some() {
        let studio = ui.global::<EqStudio>();
        studio.set_audition_playing(false);
        studio.set_audition_label(SharedString::from(""));
    }
}
