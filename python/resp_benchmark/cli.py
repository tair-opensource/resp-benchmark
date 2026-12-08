import argparse
import json
import sys
from importlib.metadata import version

from resp_benchmark.cores import parse_cores_string
from resp_benchmark.dbids import parse_dbids_string
from resp_benchmark.wrapper import Benchmark


def parse_args():
    parser = argparse.ArgumentParser(
        description="RESP Benchmark Tool",
        add_help=False,
    )

    parser.add_argument("-h", metavar="host", default="127.0.0.1", help="Server hostname (default 127.0.0.1)")
    parser.add_argument("-p", metavar="port", type=int, default=6379, help="Server port (default 6379)")
    parser.add_argument("-u", metavar="username", type=str, default="", help="Used to send ACL style \"AUTH username pass\". Needs -a.")
    parser.add_argument("-a", metavar="password", type=str, default="", help="Password for Redis Auth")
    parser.add_argument("--dbid", default="0", help="Database IDs or inclusive ranges, e.g. 0,1,2,255 or 0-2,255 (default: 0). Total requests are divided evenly between databases.")
    parser.add_argument("-c", metavar="clients", type=int, default=0, help="Number of parallel connections (0 for auto, default: 0)")
    parser.add_argument("--cores", type=str, default="", help="Physical CPU core IDs or ranges, e.g. 0-3,8 (default: all cores allowed by CPU affinity)")
    parser.add_argument("--cluster", action="store_true", help="Use cluster mode (default false)")
    parser.add_argument("-n", metavar="requests", type=int, default=0, help="Total number of requests (default 0), 0 for unlimited.")
    parser.add_argument("-t", metavar="target", type=int, default=0, help="Target number of requests per second, 0 for unlimited, recommended to be multiple of 100.")
    parser.add_argument("-s", metavar="seconds", type=int, default=0, help="Total time in seconds (default 0), 0 for unlimited.")
    parser.add_argument("-P", metavar="pipeline", type=int, default=1, help="Pipeline <numreq> requests. Default 1 (no pipeline).")
    # parser.add_argument("--tls", action="store_true", help="Use TLS for connection (default false)")
    parser.add_argument("--load", action="store_true", help="Only load data to Redis, no benchmark.")
    parser.add_argument("--short-connection", action="store_true", help="Create a new connection for each command and close it after use.")
    parser.add_argument("-q", "--quiet", action="store_true", help="Quiet mode: suppress progress output.")
    parser.add_argument("--json", action="store_true", help="Print final summary as JSON to stdout (implies quiet progress).")
    parser.add_argument("--timestamps", action="store_true", help="Prefix progress lines with UTC ISO-8601 timestamps (plain lines, no ANSI escape codes).")
    parser.add_argument("--interval", metavar="seconds", type=float, default=0.0, help="Progress report interval in seconds, e.g. 0.1 or 1 (default 0: 0.233s on TTY, 1s when piped).")
    parser.add_argument("-v", "--version", action="version", version=version("resp_benchmark"))
    parser.add_argument("--lua", action="store_true", help="Use lua script for generating random command")
    parser.add_argument("--lua-file", action="store_true", help="Use lua script file for generating random command")
    parser.add_argument("--help", action="help", help="Output this help and exit.")
    parser.add_argument("command", type=str, default="SET {key uniform 100000} {value 64}", nargs="?", help="The Redis command to benchmark (default SET {key uniform 100000} {value 64})")

    args = parser.parse_args()
    if args.P <= 0:
        parser.error("pipeline must be greater than 0")
    if args.interval < 0:
        parser.error("interval must be non-negative")
    try:
        dbids = parse_dbids_string(args.dbid)
        if args.cluster and dbids != [0]:
            parser.error("--cluster only supports dbid 0")
    except ValueError as exc:
        parser.error(str(exc))
    try:
        parse_cores_string(args.cores)
    except ValueError as exc:
        parser.error(str(exc))
    return args


def main():
    args = parse_args()
    if args.short_connection:
        if args.load:
            print("Error: short_connection mode does not support loading", file=sys.stderr)
            sys.exit(1)
        if args.P > 1:
            print("Error: short_connection mode does not support pipeline (pipeline must be 1)", file=sys.stderr)
            sys.exit(1)
    bm = Benchmark(host=args.h, port=args.p, username=args.u, password=args.a, cluster=args.cluster, cores=args.cores, timeout=30, dbid=args.dbid)

    command = args.command
    use_lua = args.lua
    if args.lua_file:
        command = open(args.command).read()
        use_lua = True

    quiet = args.quiet or args.json
    report_interval_ms = int(round(args.interval * 1000)) if args.interval > 0 else 0

    try:
        if args.load:
            result = bm.load_data(
                command=command,
                connections=args.c,
                pipeline=args.P,
                count=args.n,
                target=args.t,
                quiet=quiet,
                short_connection=args.short_connection,
                use_lua=use_lua,
                timestamps=args.timestamps,
                report_interval_ms=report_interval_ms,
            )
        else:
            result = bm.bench(
                command=command,
                connections=args.c,
                pipeline=args.P,
                count=args.n,
                target=args.t,
                seconds=args.s,
                quiet=quiet,
                short_connection=args.short_connection,
                use_lua=use_lua,
                timestamps=args.timestamps,
                report_interval_ms=report_interval_ms,
            )
    except ValueError as exc:
        print(f"Error: {exc}", file=sys.stderr)
        sys.exit(1)

    if args.json:
        payload = result.to_dict()
        payload["command"] = args.command
        payload["dbids"] = bm.dbids
        print(json.dumps(payload, ensure_ascii=False))


if __name__ == "__main__":
    main()
