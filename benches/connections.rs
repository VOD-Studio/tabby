use std::hint::black_box;

use criterion::{BenchmarkId, Criterion, Throughput, criterion_group, criterion_main};
use serde_json::{Value, json};
use tabby::connections::{Baseline, ConnectionSnapshot};

const FIXTURE: &str = include_str!("../tests/fixtures/mihomo_connections.json");
const SIZES: [usize; 3] = [100, 1_000, 10_000];

fn connection_id(index: usize) -> String {
    format!("00000000-0000-4000-8000-{index:012x}")
}

fn payload(count: usize) -> String {
    let mut snapshot: Value = serde_json::from_str(FIXTURE).expect("valid fixture JSON");
    let connections = snapshot["connections"]
        .as_array_mut()
        .expect("fixture contains a connections array");
    assert!(
        !connections.is_empty(),
        "fixture contains sample connections"
    );
    *connections = connections
        .iter()
        .cycle()
        .take(count)
        .enumerate()
        .map(|(index, sample)| {
            let mut connection = sample.clone();
            connection["id"] = json!(connection_id(index));
            connection
        })
        .collect();
    snapshot.to_string()
}

fn decode(payload: &str) -> ConnectionSnapshot {
    serde_json::from_str(payload).expect("valid connection snapshot")
}

fn previous_baseline(current: &ConnectionSnapshot) -> Baseline {
    let mut previous = current.clone();
    let count = previous.connections.len();
    for (index, connection) in previous.connections.iter_mut().enumerate() {
        // Replace one in ten IDs between frames and advance both byte counters.
        if index % 10 == 0 {
            connection.id = connection_id(count + index);
        }
        connection.upload /= 2;
        connection.download /= 2;
    }
    previous.rates(&Baseline::new()).1
}

fn connections(criterion: &mut Criterion) {
    let cases = SIZES.map(|count| (count, payload(count)));

    let mut decode_group = criterion.benchmark_group("connections/decode");
    for (count, payload) in &cases {
        decode_group.throughput(Throughput::Bytes(payload.len().try_into().unwrap()));
        decode_group.bench_with_input(BenchmarkId::from_parameter(count), payload, |b, payload| {
            b.iter(|| decode(black_box(payload)));
        });
    }
    decode_group.finish();

    let mut frame_group = criterion.benchmark_group("connections/frame");
    for (count, payload) in cases {
        let snapshot = decode(&payload);
        let previous = previous_baseline(&snapshot);

        frame_group.throughput(Throughput::Elements(count.try_into().unwrap()));
        frame_group.bench_function(BenchmarkId::new("stats", count), |b| {
            b.iter(|| black_box(&snapshot).stats());
        });
        frame_group.bench_function(BenchmarkId::new("rates", count), |b| {
            b.iter(|| black_box(&snapshot).rates(black_box(&previous)));
        });
    }
    frame_group.finish();
}

criterion_group!(benches, connections);
criterion_main!(benches);
