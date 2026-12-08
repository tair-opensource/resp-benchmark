from dataclasses import asdict, dataclass
from typing import Any, Dict

import pydantic
import redis

from .cores import parse_cores_string
from .dbids import parse_dbids_string


@dataclass
class Result:
    """
    Represents the overall result of a benchmark.

    Attributes:
        qps (float): Average queries per second.
        avg_latency_ms (float): Average latency in milliseconds.
        p99_latency_ms (float): 99th percentile latency in milliseconds.
        connections (int): The number of parallel connections.
        count (int): Total completed commands recorded.
        elapsed_seconds (float): Measurement window duration in seconds.
        p50_latency_ms (float): 50th percentile latency in milliseconds.
        p95_latency_ms (float): 95th percentile latency in milliseconds.
        p999_latency_ms (float): 99.9th percentile latency in milliseconds.
        max_latency_ms (float): Maximum observed latency in milliseconds.
        throttled (int): Number of throttled commands ignored by latency histogram.
    """
    qps: float
    avg_latency_ms: float
    p99_latency_ms: float
    connections: int
    count: int = 0
    elapsed_seconds: float = 0.0
    p50_latency_ms: float = 0.0
    p95_latency_ms: float = 0.0
    p999_latency_ms: float = 0.0
    max_latency_ms: float = 0.0
    throttled: int = 0

    def to_dict(self) -> Dict[str, Any]:
        return asdict(self)


def _to_result(ret) -> Result:
    return Result(
        qps=ret.qps,
        avg_latency_ms=ret.avg_latency_ms,
        p99_latency_ms=ret.p99_latency_ms,
        connections=ret.connections,
        count=ret.count,
        elapsed_seconds=ret.elapsed_seconds,
        p50_latency_ms=ret.p50_latency_ms,
        p95_latency_ms=ret.p95_latency_ms,
        p999_latency_ms=ret.p999_latency_ms,
        max_latency_ms=ret.max_latency_ms,
        throttled=ret.throttled,
    )


class Benchmark:
    """
    A class to perform and manage benchmark tests on a Redis server.

    Attributes:
        host (str): The host address of the Redis server.
        port (int): The port number of the Redis server.
        username (str): The username for authentication.
        password (str): The password for authentication.
        cluster (bool): Whether to connect to a Redis cluster.
        tls (bool): Whether to use TLS for the connection.
        timeout (int): Timeout for the connection in seconds.
        cores (str): Comma-separated list of CPU cores to use.
        dbid (str): Database IDs or inclusive ranges, e.g. "0-2,255" (default "0").
            A finite request count is divided evenly between these databases.
    """

    @pydantic.validate_call
    def __init__(
            self,
            host: str = "127.0.0.1",
            port: int = 6379,
            username: str = "",
            password: str = "",
            cluster: bool = False,
            # tls: bool = False,
            timeout: int = 30,
            cores: str = "",
            dbid: str = "0",
    ):
        self.host = host
        self.port = port
        self.username = username
        self.password = password
        self.cluster = cluster
        self.dbids = parse_dbids_string(dbid)
        if cluster and self.dbids != [0]:
            raise ValueError("cluster mode only supports dbid 0")
        # self.tls = tls
        self.timeout = timeout
        self.cores = parse_cores_string(cores)

    def bench(
            self,
            command: str,
            connections: int = 0,
            pipeline: int = 1,
            count: int = 0,
            target: int = 0,
            seconds: int = 0,
            quiet: bool = False,
            short_connection: bool = False,
            use_lua: bool = False,
            timestamps: bool = False,
            report_interval_ms: int = 0,
    ) -> Result:
        """
        Runs a benchmark test with the specified parameters.

        Args:
            command (str): The Redis command to benchmark.
            connections (int): The number of parallel connections.
            pipeline (int): The number of commands to pipeline.
            count (int): The total number of requests to make.
            target(int): The number of requests to send per second.
            seconds (int): The duration of the test in seconds.
            quiet: (bool): Whether to suppress output.
            short_connection (bool): If True, create a new connection for each command and close it after use.
            use_lua (bool): If True, use lua script for generating random command.
            timestamps (bool): Prefix progress output lines with UTC ISO-8601 timestamps (plain lines, no ANSI).
            report_interval_ms (int): Progress report interval in milliseconds (0 for auto: 233ms TTY / 1000ms non-TTY).
        Returns:
            Result: The results of the benchmark test.
        """
        if pipeline <= 0:
            raise ValueError("pipeline must be greater than 0")
        if report_interval_ms < 0:
            raise ValueError("report_interval_ms must be non-negative")
        if short_connection and pipeline > 1:
            raise ValueError("short_connection mode does not support pipeline (pipeline must be 1)")
        from . import _resp_benchmark_rust_lib
        ret = _resp_benchmark_rust_lib.benchmark(
            host=self.host,
            port=self.port,
            username=self.username,
            password=self.password,
            cluster=self.cluster,
            tls=False,  # TODO: Implement TLS support
            timeout=self.timeout,
            cores=self.cores,
            dbids=self.dbids,

            command=command,
            connections=connections,
            pipeline=pipeline,
            count=count,
            target=target,
            seconds=seconds,
            load=False,
            quiet=quiet,
            short_connection=short_connection,
            use_lua=use_lua,
            timestamps=timestamps,
            report_interval_ms=report_interval_ms,
        )
        return _to_result(ret)

    def load_data(
            self,
            command: str,
            count: int,
            target: int = 0,
            connections: int = 128,
            pipeline: int = 10,
            quiet: bool = False,
            short_connection: bool = False,
            use_lua: bool = False,
            timestamps: bool = False,
            report_interval_ms: int = 0,
    ) -> Result:
        """
        Load data into the Redis server using the specified command.

        Args:
            command (str): The Redis command to use for loading data.
            count (int): The total number of requests to make.
            target(int): The number of requests to send per second.
            connections (int): The number of parallel connections.
            pipeline (int): The number of commands to pipeline
            quiet: (bool): Whether to suppress output.
            short_connection (bool): If True, create a new connection for each command and close it after use.
            use_lua (bool): If True, use lua script for generating random command.
            timestamps (bool): Prefix progress output lines with UTC ISO-8601 timestamps.
            report_interval_ms (int): Progress report interval in milliseconds (0 for auto).
        """
        if pipeline <= 0:
            raise ValueError("pipeline must be greater than 0")
        if short_connection:
            raise ValueError("short_connection mode does not support loading")

        from . import _resp_benchmark_rust_lib
        ret = _resp_benchmark_rust_lib.benchmark(
            host=self.host,
            port=self.port,
            username=self.username,
            password=self.password,
            cluster=self.cluster,
            tls=False,
            timeout=self.timeout,
            cores=self.cores,
            dbids=self.dbids,

            command=command,
            connections=connections,
            pipeline=pipeline,
            count=count,
            target=target,
            seconds=0,
            load=True,
            quiet=quiet,
            short_connection=short_connection,
            use_lua=use_lua,
            timestamps=timestamps,
            report_interval_ms=report_interval_ms,
        )
        return _to_result(ret)

    def flushall(self):
        """
        Clears all data from all Redis databases.
        """
        r = redis.Redis(host=self.host, port=self.port, username=self.username, password=self.password)
        r.flushall()
