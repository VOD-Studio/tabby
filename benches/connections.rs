use std::hint::black_box;

use criterion::{BatchSize, BenchmarkId, Criterion, Throughput, criterion_group, criterion_main};
use serde_json::{Value, json};
use tabby::connections::{Baseline, ConnectionRow, ConnectionSnapshot, ConnectionTable};
use tui_input::Input;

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

fn viewport(table: &ConnectionTable) -> [Option<&ConnectionRow>; 16] {
    let visible = table.visible();
    let middle = visible.len() / 2;
    std::array::from_fn(|offset| visible.get(middle + offset).copied())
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
    for (count, payload) in &cases {
        let snapshot = decode(payload);
        let previous = previous_baseline(&snapshot);

        frame_group.throughput(Throughput::Elements((*count).try_into().unwrap()));
        frame_group.bench_function(BenchmarkId::new("stats", count), |b| {
            b.iter(|| black_box(&snapshot).stats());
        });
        frame_group.bench_function(BenchmarkId::new("rates", count), |b| {
            b.iter(|| black_box(&snapshot).rates(black_box(&previous)));
        });
    }
    frame_group.finish();

    let mut table_group = criterion.benchmark_group("connections/table");
    for (count, payload) in cases {
        let rows: Vec<_> = decode(&payload)
            .connections
            .into_iter()
            .map(|connection| ConnectionRow {
                connection,
                rate: None,
                fresh: false,
            })
            .collect();
        let mut table = ConnectionTable::default();
        table.set_rows(Some(rows.clone()));
        table_group.bench_function(BenchmarkId::new("viewport_unfiltered", count), |b| {
            b.iter(|| viewport(black_box(&table)));
        });

        // The fixture has both proxied and direct connections. Search by route
        // with mixed case, as in the TUI, and leave the filter on between reads.
        table.edit_filter(|filter| *filter = Input::new("pRoXy".to_owned()));
        table_group.bench_function(BenchmarkId::new("viewport_filtered", count), |b| {
            b.iter(|| viewport(black_box(&table)));
        });
        table_group.bench_function(BenchmarkId::new("selected_filtered", count), |b| {
            b.iter(|| black_box(&table).selected(black_box(count / 2)));
        });
        table_group.bench_function(BenchmarkId::new("replace_filtered", count), |b| {
            b.iter_batched(
                || rows.clone(),
                |rows| {
                    table.set_rows(Some(rows));
                    black_box(table.selected(count / 2));
                },
                BatchSize::PerIteration,
            );
        });
    }
    table_group.finish();
}

criterion_group!(benches, connections);
criterion_main!(benches);
