"""Runs the commands on standard input, one per line, several at a time.

Every command runs even when another fails, and the output of each is printed
whole, in the order given. Exits with an error when any command failed.
"""
import argparse
from concurrent.futures import ThreadPoolExecutor
import os
import shlex
import subprocess
import sys
import time


def run(command):
    started = time.monotonic()
    arguments = shlex.split(command)
    if arguments[0] == 'python':
        arguments[0] = sys.executable
    try:
        finished = subprocess.run(arguments, stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
        code, output = finished.returncode, finished.stdout
    except OSError as error:
        code, output = 127, f'{error}\n'.encode()
    return code, output, time.monotonic() - started


def main(arguments=None, commands=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--jobs', type=int, default=os.cpu_count())
    args = parser.parse_args(arguments)
    lines = [line.strip() for line in (sys.stdin if commands is None else commands)]
    lines = [line for line in lines if line]
    if not lines:
        raise SystemExit('No commands to run')
    failed = []
    with ThreadPoolExecutor(args.jobs) as pool:
        for command, (code, output, seconds) in zip(lines, pool.map(run, lines), strict=True):
            print(f'$ {command}', flush=True)
            sys.stdout.buffer.write(output)
            print(f'{"PASS" if code == 0 else f"FAIL ({code})"} in {seconds:.0f}s', flush=True)
            if code:
                failed.append(command)
    if failed:
        raise SystemExit('\n'.join([f'{len(failed)} of {len(lines)} commands failed:', *failed]))
    print(f'{len(lines)} commands passed')


if __name__ == '__main__':
    main()
