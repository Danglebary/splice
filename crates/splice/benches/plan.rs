use std::collections::BTreeMap;
use std::hint::black_box;
use std::time::Duration;

use criterion::{BenchmarkId, Criterion, Throughput, criterion_group, criterion_main};
use splice::script::{Script, parse};

const ITEM_COUNTS: [usize; 3] = [400, 4_000, 40_000];
const SAMPLE_COUNT: usize = 10;
const WARM_UP_SECONDS: u64 = 1;
const MEASUREMENT_SECONDS: u64 = 3;
const PATH: &str = "file";
const LAST_LINE: &str = "// end of items";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Outcome {
    Applied,
    Refused,
}

struct Case {
    name: &'static str,
    hunk: &'static str,
    outcome: Outcome,
}

const CASES: [Case; 5] = [
    Case {
        name: "line",
        hunk: "@@\n-    let value = 1;\n+    let value = 0;\n",
        outcome: Outcome::Applied,
    },
    Case {
        name: "elision-to-absent-line",
        hunk: "@@\n }\n~\n-absent\n+present\n",
        outcome: Outcome::Refused,
    },
    Case {
        name: "elision-to-last-line",
        hunk: "@@ all\n }\n~\n-// end of items\n+// end\n",
        outcome: Outcome::Applied,
    },
    Case {
        name: "inline",
        hunk: "@@ inline\n-item_1()\n+item_one()\n",
        outcome: Outcome::Applied,
    },
    Case {
        name: "regex",
        hunk: "@@ regex all\n-value = (\\d+);\n+value = ${1}u32;\n",
        outcome: Outcome::Applied,
    },
];

fn plan_by_length(criterion: &mut Criterion) {
    for case in &CASES {
        let script = parsed(case.hunk);
        let mut group = criterion.benchmark_group(case.name);
        for count in ITEM_COUNTS {
            let text = items(count);
            let texts = BTreeMap::from([(PATH, Some(text.as_str()))]);
            let planned = script.plan(&texts);
            let outcome = if planned.is_ok() {
                Outcome::Applied
            } else {
                Outcome::Refused
            };
            assert_eq!(outcome, case.outcome, "{} plans as it declares", case.name);
            let line_count = text.lines().count();
            let Ok(elements) = u64::try_from(line_count) else {
                unreachable!("a line count fits a u64");
            };
            group.throughput(Throughput::Elements(elements));
            let id = BenchmarkId::from_parameter(line_count);
            group.bench_with_input(id, &texts, |bencher, texts| {
                bencher.iter(|| {
                    let originals = black_box(texts);
                    let declared = black_box(&script);
                    declared.plan(originals)
                });
            });
        }
        group.finish();
    }
}

fn parsed(hunk: &str) -> Script {
    let text = format!("=== {PATH}\n{hunk}");
    let Ok(script) = parse(&text) else {
        unreachable!("every case's hunk is written in the grammar");
    };
    assert_eq!(script.hunk_count(), 1, "a case declares one hunk");
    script
}

fn items(count: usize) -> String {
    assert!(count > 0, "a file holds at least one item");
    let mut text = String::new();
    for index in 0..count {
        let item = format!("fn item_{index}() {{\n    let value = {index};\n}}\n");
        text.push_str(&item);
    }
    text.push_str(LAST_LINE);
    text.push('\n');
    text
}

fn configured() -> Criterion {
    let warm_up = Duration::from_secs(WARM_UP_SECONDS);
    let measurement = Duration::from_secs(MEASUREMENT_SECONDS);
    Criterion::default()
        .sample_size(SAMPLE_COUNT)
        .warm_up_time(warm_up)
        .measurement_time(measurement)
}

criterion_group! {
    name = benches;
    config = configured();
    targets = plan_by_length
}
criterion_main!(benches);
