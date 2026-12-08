use std::fmt::Display;
use std::sync::atomic::{AtomicU64, Ordering};

pub struct Histogram {
    cnt: AtomicU64,
    sum_us: AtomicU64,
    max_us: AtomicU64,
    buckets: Vec<AtomicU64>,
}

impl Histogram {
    // PRECISION:
    // 0-99: 10us (<1ms)
    // 100-199: 100us (<10ms)
    // 200-299: 1ms (<100ms)
    // 300-399: 10ms (<1s)
    // 400-499: 100ms (<10s)
    // 500-599: 1s (<100s)
    // 600-699: 10s (<1000s)
    // 700: >=1000s
    const BUCKET_COUNT: usize = 701;

    pub fn new() -> Histogram {
        let mut buckets = Vec::with_capacity(Self::BUCKET_COUNT);
        for _ in 0..Self::BUCKET_COUNT {
            buckets.push(AtomicU64::new(0));
        }
        Histogram {
            cnt: AtomicU64::new(0),
            sum_us: AtomicU64::new(0),
            max_us: AtomicU64::new(0),
            buckets,
        }
    }

    fn bucket_index(latency_us: u64) -> usize {
        let index = match latency_us {
            0..=999 => latency_us / 10,                                  // <1ms precision 10us
            1_000..=9_999 => 100 + (latency_us / 100),                   // <10ms precision 100us
            10_000..=99_999 => 200 + (latency_us / 1_000),               // <100ms precision 1ms
            100_000..=999_999 => 300 + (latency_us / 10_000),            // <1s precision 10ms
            1_000_000..=9_999_999 => 400 + (latency_us / 100_000),       // <10s precision 100ms
            10_000_000..=99_999_999 => 500 + (latency_us / 1_000_000),   // <100s precision 1s
            100_000_000..=999_999_999 => 600 + (latency_us / 10_000_000), // <1000s precision 10s
            _ => 700,                                                     // >=1000s
        };
        index as usize
    }

    pub fn record_n(&self, latency_us: u64, count: u64) {
        if count == 0 {
            return;
        }
        let index = Self::bucket_index(latency_us);
        self.cnt.fetch_add(count, Ordering::Relaxed);
        self.sum_us.fetch_add(latency_us.saturating_mul(count), Ordering::Relaxed);
        self.max_us.fetch_max(latency_us, Ordering::Relaxed);
        self.buckets[index].fetch_add(count, Ordering::Relaxed);
    }

    #[allow(dead_code)]
    pub fn record(&self, latency_us: u64) {
        self.record_n(latency_us, 1);
    }

    #[allow(dead_code)]
    pub fn clear(&self) {
        self.cnt.store(0, Ordering::Relaxed);
        self.sum_us.store(0, Ordering::Relaxed);
        self.max_us.store(0, Ordering::Relaxed);
        for bucket in &self.buckets {
            bucket.store(0, Ordering::Relaxed);
        }
    }

    #[allow(dead_code)]
    pub fn un_record(&self, latency_us: u64) {
        let index = Self::bucket_index(latency_us);
        self.cnt.fetch_sub(1, Ordering::Relaxed);
        self.sum_us.fetch_sub(latency_us, Ordering::Relaxed);
        self.buckets[index].fetch_sub(1, Ordering::Relaxed);
    }

    fn bucket_unit_us(index: u64) -> u64 {
        match index {
            0..=99 => index * 10,                    // precision 10us
            100..=199 => (index - 100) * 100,        // precision 100us
            200..=299 => (index - 200) * 1_000,      // precision 1ms
            300..=399 => (index - 300) * 10_000,     // precision 10ms
            400..=499 => (index - 400) * 100_000,    // precision 100ms
            500..=599 => (index - 500) * 1_000_000,  // precision 1s
            600..=699 => (index - 600) * 10_000_000, // precision 10s
            _ => 1_000_000_000,                      // >=1000s
        }
    }

    pub fn cnt(&self) -> u64 {
        self.cnt.load(Ordering::Relaxed)
    }

    pub fn avg(&self) -> u64 {
        let cnt = self.cnt();
        if cnt == 0 {
            return 0;
        }
        self.sum_us.load(Ordering::Relaxed) / cnt
    }

    pub fn max(&self) -> u64 {
        self.max_us.load(Ordering::Relaxed)
    }

    pub fn percentile(&self, percentile: f64) -> u64 {
        let cnt = self.cnt();
        if cnt == 0 {
            return 0;
        }
        let mut sum = 0;
        let target = (cnt as f64 * percentile) as u64;
        for (i, bucket) in self.buckets.iter().enumerate() {
            sum += bucket.load(Ordering::Relaxed);
            if sum > 0 && sum >= target {
                return Histogram::bucket_unit_us(i as u64);
            }
        }
        0
    }

    fn humanize_us(latency_us: u64) -> String {
        match latency_us {
            0 => "<0.01ms".to_string(),
            1..=999 => format!("{:.2}ms", latency_us as f64 / 1_000.0),
            1_000..=9_999 => format!("{:.1}ms", latency_us as f64 / 1_000.0),
            10_000..=99_999 => format!("{:.0}ms", latency_us as f64 / 1_000.0),
            100_000..=999_999 => format!("{:.2}s", latency_us as f64 / 1_000_000.0),
            1_000_000..=99_999_999 => format!("{:.1}s", latency_us as f64 / 1_000_000.0),
            _ => format!("{:.0}s", latency_us as f64 / 1_000_000.0),
        }
    }
}

impl Display for Histogram {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let cnt = self.cnt();
        if cnt == 0 {
            return write!(f, "no data");
        }
        let avg = self.avg();
        let p99 = self.percentile(0.99);
        let max = self.max();

        write!(f, "cnt: {}, avg: {}, p99: {}, max: {}", cnt, Histogram::humanize_us(avg), Histogram::humanize_us(p99), Histogram::humanize_us(max))
    }
}

#[cfg(test)]
mod tests {
    use super::Histogram;

    #[test]
    fn test() {
        let histogram = Histogram::new();
        for i in 0..1000 {
            histogram.record(i * 1000);
        }
        println!("{}", histogram);

        let src = [0, 9, 10, 99, 100, 999, 1_000, 9_999, 10_000, 99_999, 100_000, 999_999, 1_000_000, 9_999_999, 10_000_000, 65_432_100, 120_000_000, 1_200_000_000];
        let dst = [0, 0, 10, 90, 100, 990, 1_000, 9_900, 10_000, 99_000, 100_000, 990_000, 1_000_000, 9_900_000, 10_000_000, 65_000_000, 120_000_000, 1_000_000_000];
        for i in 0..src.len() {
            let histogram = Histogram::new();
            histogram.record_n(src[i], 1000);

            assert_eq!(histogram.cnt(), 1000);
            assert_eq!(histogram.avg(), src[i]);
            assert_eq!(histogram.max(), src[i]);
            assert_eq!(histogram.percentile(0.0), dst[i]);
            assert_eq!(histogram.percentile(0.5), dst[i]);
            assert_eq!(histogram.percentile(0.99), dst[i]);
            assert_eq!(histogram.percentile(0.999), dst[i]);
            assert_eq!(histogram.percentile(1.0), dst[i]);
        }
    }

    #[test]
    fn test_clear_resets_exact_avg_and_max() {
        let histogram = Histogram::new();
        histogram.record_n(25_000_000, 10);
        assert_eq!(histogram.avg(), 25_000_000);
        assert_eq!(histogram.max(), 25_000_000);
        histogram.clear();
        assert_eq!(histogram.cnt(), 0);
        assert_eq!(histogram.avg(), 0);
        assert_eq!(histogram.max(), 0);
        assert_eq!(histogram.percentile(0.99), 0);
    }
}
