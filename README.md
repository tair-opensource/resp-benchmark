# resp-benchmark

<p align="center">
  <strong>A high-performance benchmark tool for RESP-compatible databases (Redis, Valkey, Tair, and more)</strong>
</p>

<p align="center">
  Built with Rust for maximum throughput &bull; Python bindings for ease of use
</p>

<p align="center">
  <a href="https://github.com/tair-opensource/resp-benchmark/actions/workflows/CI.yml">
    <img src="https://img.shields.io/github/actions/workflow/status/tair-opensource/resp-benchmark/CI.yml?label=CI" alt="CI">
  </a>
  <a href="https://pypi.org/project/resp-benchmark/">
    <img src="https://img.shields.io/pypi/v/resp-benchmark?color=%231772b4&label=PyPI&logo=pypi" alt="PyPI Version">
  </a>
  <a href="https://pypi.org/project/resp-benchmark/">
    <img src="https://img.shields.io/pypi/dw/resp-benchmark?color=%231ba784&label=Downloads&logo=pypi" alt="PyPI Downloads">
  </a>
  <a href="https://github.com/tair-opensource/resp-benchmark/blob/main/LICENSE">
    <img src="https://img.shields.io/github/license/tair-opensource/resp-benchmark?color=blue" alt="License">
  </a>
  <a href="https://github.com/tair-opensource/resp-benchmark/stargazers">
    <img src="https://img.shields.io/github/stars/tair-opensource/resp-benchmark?style=social" alt="GitHub Stars">
  </a>
</p>

<p align="center">
  English | <a href="README_zh.md">中文</a>
</p>

![resp-benchmark](./docs/banner.svg)

---

## Why not redis-benchmark?

| | redis-benchmark | resp-benchmark |
|---|---|---|
| **Payloads** | Repeats identical bytes | Fresh random keys and values per request |
| **Distributions** | Uniform `-r` only | `uniform`, `zipfian` (hot keys), `sequence` (`--load`) |
| **Commands** | Limited built-in `-t` set | Any RESP command + Lua 5.4 (`bench.key`, `json.encode`) |
| **Cluster** | Fixed key hits a single slot | Keys spread across all hash slots |
| **Automation** | CLI text only | Python API, `--json`, ANSI-free logs, auto-connections (`-c 0`), `--short-connection` |

## Installation

### For Humans

```bash
pip install resp-benchmark
```

Requires Python 3.9+. Prebuilt wheels are available for Linux, macOS, and Windows.

### For LLM Agents

`resp-benchmark` provides a single-file, machine-readable reference following the [llms.txt](https://llmstxt.org/) standard:

- **Agent reference (`llms.txt`)**: `https://raw.githubusercontent.com/tair-opensource/resp-benchmark/main/llms.txt` ([local file](./llms.txt))

## Quick Start

### Command Line

```bash
# Basic benchmark: SET random keys with 64-byte values for 10 seconds
resp-benchmark -s 10 "SET {key uniform 100000} {value 64}"

# Load 1M key-value pairs, then benchmark reads
resp-benchmark --load -n 1000000 "SET {key sequence 1000000} {value 64}"
resp-benchmark -s 10 "GET {key uniform 1000000}"

# 128 connections, pipeline depth 10, run 30 seconds, emit JSON summary
resp-benchmark -c 128 -P 10 -s 30 --json "SET {key uniform 1000000} {value 128}"

# Using Lua script inline
resp-benchmark --lua -s 10 "local key = bench.key(10000, 'uniform', 'test'); function generate() return {'SET', key(), bench.value(64)()} end"

# Using Lua script file
resp-benchmark --lua-file -s 10 workloads/hello.lua
```

### Python Library

```python
from resp_benchmark import Benchmark

bm = Benchmark(host="127.0.0.1", port=6379)

# Load test data
bm.load_data(
    command="SET {key sequence 1000000} {value 64}",
    count=1000000,
    connections=128
)

# Run benchmark
result = bm.bench(
    command="GET {key uniform 1000000}",
    seconds=30,
    connections=64
)

print(f"QPS: {result.qps}")
print(f"Avg Latency: {result.avg_latency_ms}ms")
print(f"P99 Latency: {result.p99_latency_ms}ms")
```

## Command Syntax

resp-benchmark uses a placeholder system to generate varied, realistic test data. Placeholders are enclosed in `{}` within the command string.

### Key Placeholders

| Placeholder | Description | Example |
|---|---|---|
| `{key uniform N}` | Random key from `key_0000000000` to `key_{N-1}`, each equally likely | `{key uniform 100000}` → `key_0000042371` |
| `{key sequence N}` | Sequential key from 0 to N-1, wrapping around. Ideal for loading data because each key is written exactly once before repeating. | `{key sequence 100000}` → `key_0000000000`, `key_0000000001`, ... |
| `{key zipfian N}` | Zipfian distribution (exponent 1.03): a small fraction of keys receive most requests, simulating real-world cache access patterns. | `{key zipfian 100000}` → frequently `key_0000000001`, rarely `key_0000099999` |

### Value Placeholders

| Placeholder | Description | Example |
|---|---|---|
| `{value N}` | Random alphanumeric string of N bytes, different on every request | `{value 64}` → `a8x9mK2pQ7...` (64 bytes) |
| `{rand N}` | Random integer from 0 to N-1 | `{rand 1000}` → `742` |
| `{range N W}` | Two integers: a random start in [0, N-1] and start+W (clamped to N-1). Useful for range queries. | `{range 1000 10}` → `45 55` |

### Example Commands

```bash
# String operations
SET {key uniform 1000000} {value 64}
GET {key uniform 1000000}
INCR {key uniform 100000}

# List operations
LPUSH {key uniform 1000} {value 64}
LINDEX {key uniform 1000} {rand 100}

# Set operations
SADD {key uniform 1000} {value 64}
SISMEMBER {key uniform 1000} {value 64}

# Sorted Set operations
ZADD {key uniform 1000} {rand 1000} {value 64}
ZRANGEBYSCORE {key uniform 1000} {range 1000 100}

# Hash operations
HSET {key uniform 1000} {key uniform 100} {value 64}
HGET {key uniform 1000} {key uniform 100}
```

## Lua Script Support

For commands that require dynamic logic (conditional branching, computed fields, JSON payloads), use Lua scripts instead of simple placeholders.

### Lua API

The global `bench` object provides generator functions:

**`bench.key(range, distribution, name)`** — Creates a key generator. `distribution` is `"uniform"`, `"sequence"`, or `"zipfian"`. `name` identifies the generator; generators with the same name share state across threads, ensuring sequence generators don't produce duplicates.

**`bench.value(size)`** — Creates a generator that produces a random alphanumeric string of `size` bytes on each call.

**`bench.rand(range)`** — Creates a generator that returns a random integer in [0, range-1] on each call.

**`json.encode(data)`** — Converts a Lua table to a JSON string.

### Script Structure

Every Lua script must define a global `generate` function that returns an array of strings representing a Redis command:

```lua
function generate()
    return { "COMMAND", "arg1", "arg2", ... }
end
```

### Examples

#### Basic SET

```lua
local key_gen = bench.key(10000, "uniform", "my_key")
local value_gen = bench.value(64)
function generate()
    return { "SET", key_gen(), value_gen() }
end
```

#### Mixed Read/Write (50/50)

```lua
local key_gen = bench.key(10000, "uniform", "cond_key")
local value_gen = bench.value(64)
local rand_gen = bench.rand(100)
function generate()
    local key = key_gen()
    local value = value_gen()
    local num = rand_gen()

    if num < 50 then
        return { "SET", key, value }
    else
        return { "GET", key }
    end
end
```

#### Hash Operations

```lua
local key_gen = bench.key(1000, "uniform", "hash_key")
local field_gen = bench.key(100, "zipfian", "hash_field")
local value_gen = bench.value(32)
function generate()
    return { "HSET", key_gen(), field_gen(), value_gen() }
end
```

#### JSON Payloads

```lua
local key_gen = bench.key(1000, "uniform", "json_key")
local id_rand = bench.rand(10000)
local name_rand = bench.rand(1000)
local score_rand = bench.rand(100)
function generate()
    local data = {
        id = id_rand(),
        name = "user_" .. name_rand(),
        score = score_rand()
    }
    local json_str = json.encode(data)
    return { "SET", key_gen(), json_str }
end
```

## Command Line Options

| Option | Description | Default |
|---|---|---|
| `-h` | Server hostname | 127.0.0.1 |
| `-p` | Server port | 6379 |
| `-u` | Username for ACL authentication | "" |
| `-a` | Password for authentication | "" |
| `--dbid` | Database IDs or inclusive ranges, e.g. `0,1,2,255` or `0-2,255` | 0 |
| `-c` | Number of connections (0 = auto-scaling) | 0 |
| `-n` | Total number of requests (0 = unlimited) | 0 |
| `-s` | Duration in seconds (0 = unlimited) | 0 |
| `-t` | Target QPS (0 = unlimited) | 0 |
| `-P` | Pipeline depth | 1 |
| `--cores` | Physical CPU core IDs or ranges (e.g. `0-3,8`); respects CPU affinity | all allowed |
| `--cluster` | Enable Redis cluster mode | false |
| `--load` | Load data only, skip benchmarking | false |
| `--short-connection` | Create a new connection for each command | false |
| `--lua` | Treat the command string as a Lua script | false |
| `--lua-file` | Treat the command string as a path to a Lua script file | false |
| `-q`, `--quiet` | Quiet mode: suppress progress output | false |
| `--json` | Output final summary as JSON to stdout | false |
| `--timestamps` | Prefix progress lines with UTC ISO-8601 timestamps (plain lines, no ANSI) | false |
| `--interval` | Progress report interval in seconds (`0` = 0.233s TTY / 1s piped) | 0 |

## Advanced Features

### Multiple Databases

```bash
resp-benchmark --dbid 0,1,2,255 -c 16 -n 100000 "SET {key sequence 100000} {value 64}"
resp-benchmark --dbid 0-2,255 --load -c 1 -P 10 -n 100003 "SET {key sequence 100003} {value 64}"
```

Each connection selects its database during setup and keeps using it. A finite total request count (`-n`) is divided evenly across the selected databases; any remainder goes to the first IDs in the supplied order. For example, 100 requests across `0-2` execute 34, 33, and 33 requests. Duplicate IDs are ignored.

Once a database's quota is exhausted, a long connection executes `SELECT` to serve another database with requests remaining, without reconnecting. Switching occurs after the previous pipeline has completed; `SELECT` does not count toward the request quota or command latency. This also works with fewer connections than databases, automatic connection scaling, pipelines, data loading, and short connections. Short connections still create a new connection for each request. The connection limit is shared across all databases.

The guarantee applies to issued requests when the full count completes, not unique keys or successful writes. Repeated keys may overwrite data. Time-only runs, early termination, and server errors can result in unequal data volumes. In time-only runs, long connections are assigned databases in rotation; use at least as many connections as databases to cover every database. The server must support all selected IDs (e.g. DB 255 requires at least 256 configured databases). Redis cluster mode only supports DB 0.

### Connection Auto-scaling

When `-c 0` (the default), resp-benchmark starts with a small number of connections and progressively doubles them. Once doubling no longer increases throughput (QPS growth < 30%), the connection count is locked in and the real benchmark begins. This finds the optimal connection count automatically.

```bash
resp-benchmark -c 0 -s 30 "GET {key uniform 100000}"
```

### CPU Core Affinity

Pin benchmark threads to specific CPU cores to reduce context-switch jitter and get more stable results:

```bash
resp-benchmark --cores 0,1,2,3 -s 10 "SET {key uniform 100000} {value 64}"
```

### Rate Limiting

Control request rate for gradual load testing. Useful for finding the QPS threshold where latency spikes:

```bash
resp-benchmark -t 10000 -s 30 "SET {key uniform 100000} {value 64}"
```

### Pipeline

Send multiple commands per round-trip to maximize throughput. Higher pipeline depth reduces per-command latency overhead but increases per-batch latency:

```bash
resp-benchmark -P 10 -c 128 -s 30 "SET {key uniform 100000} {value 64}"
```

### Cluster Mode

Automatically distribute requests across all cluster nodes based on key hash slots:

```bash
resp-benchmark --cluster -h cluster-endpoint -p 7000 -s 30 "SET {key uniform 100000} {value 64}"
```

### Script & CI Output

When stdout is redirected or piped, `resp-benchmark` automatically disables ANSI color and cursor-overwrite escape codes and logs clean lines every 1s by default. Use `--json` for structured output, or `--timestamps` with `--interval` for time-series logs:

```bash
# Machine-readable summary (qps, count, elapsed_seconds, avg/p50/p95/p99/p999/max_latency_ms, throttled)
resp-benchmark -c 64 -s 30 --json "GET {key uniform 1000000}"

# UTC-timestamped progress every 0.5s
resp-benchmark -c 64 -s 30 --timestamps --interval 0.5 "GET {key uniform 1000000}"
```

### Short Connection Mode

Create and close a TCP connection for every single command. This measures connection establishment overhead, which is important when benchmarking proxies (like Twemproxy, Codis) or connection pooling layers.

Limitations: not compatible with `--load`; pipeline must be 1.

```bash
resp-benchmark --short-connection -c 50 -s 10 "PING"
```

## Performance Tips

1. **Pre-load data**: Use `--load` with `sequence` keys to populate test data before read benchmarks, so reads don't hit empty keys.
2. **Start with auto connections**: Let `-c 0` find the optimal count, then hardcode it for reproducible runs.
3. **Match key distribution to your workload**: Use `uniform` for cache scenarios, `zipfian` for realistic production traffic, `sequence` for bulk imports.
4. **Pipeline for throughput, no pipeline for latency**: Use `-P 10` when measuring maximum throughput; use `-P 1` when measuring per-command latency.
5. **Clean state between tests**: Run `FLUSHALL` between test runs to avoid interference.

### Typical Workflow

```bash
# 1. Clear existing data
redis-cli FLUSHALL

# 2. Load 1M key-value pairs
resp-benchmark --load -c 256 -P 10 -n 1000000 "SET {key sequence 1000000} {value 64}"

# 3. Benchmark different access patterns
resp-benchmark -c 128 -s 30 "GET {key uniform 1000000}"    # Random access
resp-benchmark -c 128 -s 30 "GET {key zipfian 1000000}"    # Hot-key access
```

## Examples

### String Operations

```bash
resp-benchmark --load -n 1000000 "SET {key sequence 1000000} {value 64}"
resp-benchmark -s 10 "GET {key uniform 1000000}"
resp-benchmark -s 10 "SET {key uniform 10000} {value 1024}"
resp-benchmark -s 10 "INCR {key uniform 10000}"
```

### List Operations

```bash
resp-benchmark --load -n 1000000 "LPUSH {key sequence 1000} {value 64}"
resp-benchmark -s 10 "LINDEX {key uniform 1000} {rand 1000}"
resp-benchmark -s 10 "LRANGE {key uniform 1000} {range 1000 10}"
```

### Set Operations

```bash
resp-benchmark --load -n 1000000 "SADD {key sequence 1000} {key sequence 1000}"
resp-benchmark -s 10 "SISMEMBER {key uniform 1000} {key uniform 1000}"
```

### Sorted Set Operations

```bash
resp-benchmark --load -n 1000000 "ZADD {key sequence 1000} {rand 10000} {key sequence 1000}"
resp-benchmark -s 10 "ZSCORE {key uniform 1000} {key uniform 1000}"
resp-benchmark -s 10 "ZRANGEBYSCORE {key uniform 1000} {range 10000 100}"
```

### Hash Operations

```bash
resp-benchmark --load -n 1000000 "HSET {key sequence 1000} {key sequence 100} {value 64}"
resp-benchmark -s 10 "HGET {key uniform 1000} {key uniform 100}"
```

### EVALSHA

```bash
redis-cli SCRIPT LOAD "return redis.call('SET', KEYS[1], ARGV[1])"
resp-benchmark -s 10 "EVALSHA d8f2fad9f8e86a53d2a6ebd960b33c4972cacc37 1 {key uniform 100000} {value 64}"
```

## Python Library API

### Initialization

```python
from resp_benchmark import Benchmark

# Basic connection
bm = Benchmark(host="127.0.0.1", port=6379)

# With authentication
bm = Benchmark(host="redis.example.com", port=6379, username="user", password="pass")

# Cluster mode
bm = Benchmark(host="cluster-endpoint", port=7000, cluster=True)

# Pin to specific CPU cores
bm = Benchmark(host="127.0.0.1", port=6379, cores="0,1,2,3")

# Divide a finite request count evenly across databases
bm = Benchmark(host="127.0.0.1", port=6379, dbid="0-2,255")
```

### Loading Data

```python
bm.load_data(
    command="SET {key sequence 1000000} {value 64}",
    count=1000000,
    connections=128,
    pipeline=10
)
```

### Benchmarking

```python
# Time-based
result = bm.bench(command="GET {key uniform 1000000}", seconds=30, connections=64)

# Count-based
result = bm.bench(command="GET {key uniform 1000000}", count=1000000, connections=64)

# With pipeline
result = bm.bench(command="SET {key uniform 1000000} {value 64}", seconds=30, connections=64, pipeline=10)

# Short connection
result = bm.bench(command="PING", seconds=30, connections=50, short_connection=True)

# Lua script
lua_script = """
local user_id = bench.key(10000, "uniform", "user_id")
local data = bench.value(64)
function generate()
    return { "SET", user_id(), data() }
end
"""
result = bm.bench(command=lua_script, seconds=30, connections=64, use_lua=True)
```

### Result Analysis

```python
print(f"QPS: {result.qps:.2f}")
print(f"Count: {result.count}, Elapsed: {result.elapsed_seconds:.2f}s")
print(f"Avg: {result.avg_latency_ms:.2f}ms, P50: {result.p50_latency_ms:.2f}ms, P95: {result.p95_latency_ms:.2f}ms, P99: {result.p99_latency_ms:.2f}ms, P999: {result.p999_latency_ms:.2f}ms, Max: {result.max_latency_ms:.2f}ms")
print(f"Connections: {result.connections}, Throttled: {result.throttled}")
```

## Contributing

Contributions are welcome! Please feel free to submit pull requests or open issues.

## License

This project is licensed under the MIT License - see the [LICENSE](LICENSE) file for details.
