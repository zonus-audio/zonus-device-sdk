use std::any::Any;

use zonus_device_sdk::{Block, DeviceDef, Processor, State, plugin_id};
use zonus_device_testkit::Library;

#[derive(Default)]
struct StagedLatency {
    latency: u32,
    activating: bool,
    restart: bool,
}

impl Processor for StagedLatency {
    fn activate(&mut self, _: f64, _: u32) {
        self.activating = true;
        self.restart = false;
    }

    fn prime(&mut self, _: &[f64]) {
        self.activating = false;
    }

    fn receive(&mut self, data: Box<dyn Any + Send>) -> Option<Box<dyn Any + Send>> {
        let next = *data.downcast_ref::<u32>().unwrap();
        if self.activating {
            self.latency = next;
        } else {
            self.restart = self.latency != next;
        }
        Some(data)
    }

    fn take_restart_request(&mut self) -> bool {
        std::mem::take(&mut self.restart)
    }

    fn latency(&self) -> u32 {
        self.latency
    }

    fn process(&mut self, _: &mut Block, _: &[f64]) {}
}

static DEVICE: DeviceDef = DeviceDef {
    id: "stagedlatency",
    name: "Staged Latency",
    create: || Box::<StagedLatency>::default(),
    prepare: Some(|state, _, _| {
        let lead = state.extra.get("lead").and_then(|v| v.as_u64());
        let value = lead.map_or(0, |v| v as u32);
        Some(Box::new(value))
    }),
    ..DeviceDef::DEFAULTS
};

static DEVICES: [&DeviceDef; 1] = [&DEVICE];
zonus_device_sdk::export_devices!(&DEVICES);

#[test]
fn a_prepared_latency_is_advertised_on_reactivation() {
    let host = Library::from_entry(&clap_entry).unwrap();
    let mut device = host.create(&plugin_id(DEVICE.id)).unwrap();
    let mut state = State::new(DEVICE.id);
    device.activate(48_000.0, 64);
    let input = vec![vec![0.0; 64]; 2];

    for (old, next) in [(0, 27), (27, 0)] {
        state.extra.insert("lead".into(), next.into());
        assert!(device.load_state(&state.to_bytes()));
        let calls = device.host_calls();
        device.process(&input, &[]);
        assert!(device.idle());
        assert_eq!(device.latency(), old);
        assert_eq!(device.host_calls().restarts, calls.restarts + 1);
        assert_eq!(device.host_calls().latency_changed, calls.latency_changed);
        device.deactivate();
        device.activate(48_000.0, 64);
        assert_eq!(device.latency(), next);
        assert_eq!(
            device.host_calls().latency_changed,
            calls.latency_changed + 1
        );
    }
}
