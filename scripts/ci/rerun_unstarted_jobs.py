"""Runs a CI run's jobs again when GitHub never gave them a runner.

GitHub drops a job that waits too long for a hosted runner, which happens to
the macOS jobs when they are in short supply. Nothing of the job has run, so
trying again hides no failure. A run with any other failure is left alone.
"""
import json
import os
import subprocess

NOT_ACQUIRED = 'was not acquired by Runner'
MAX_ATTEMPTS = 10
FINISHED_WELL = ('success', 'skipped', 'neutral')


def reason_to_leave(run, jobs, annotations, newest_run_id):
    """Why `run` should not be run again, or None when it should.

    `annotations` returns the messages GitHub attached to a job.
    """
    if run['run_attempt'] >= MAX_ATTEMPTS:
        return f'already tried {run["run_attempt"]} times'
    if newest_run_id != run['id']:
        # Both would be in one concurrency group, and this would cancel it.
        return f'run {newest_run_id} replaced it'
    unfinished = [job for job in jobs if job['conclusion'] not in FINISHED_WELL]
    if not unfinished:
        return 'no job is missing'
    for job in unfinished:
        if job.get('runner_name') or not any(NOT_ACQUIRED in text for text in annotations(job)):
            return f'{job["name"]} ended as {job["conclusion"]} for another reason'
    return None


def gh(*arguments):
    return subprocess.run(['gh', 'api', *arguments], check=True, capture_output=True, text=True).stdout


def main():
    repository = f'repos/{os.environ["GITHUB_REPOSITORY"]}'
    run = json.loads(gh(f'{repository}/actions/runs/{os.environ["RUN_ID"]}'))
    jobs = json.loads(gh('--paginate', '--slurp',
                         f'{repository}/actions/runs/{run["id"]}/jobs?filter=latest&per_page=100'))
    jobs = [job for page in jobs for job in page['jobs']]
    # Runs come newest first. A fork can use a branch name of this repository.
    runs = json.loads(gh('--method', 'GET', f'{repository}/actions/workflows/{run["workflow_id"]}/runs',
                         '-f', f'branch={run["head_branch"]}', '-f', f'event={run["event"]}',
                         '-F', 'per_page=50'))['workflow_runs']
    same = [other['id'] for other in runs
            if (other['head_repository'] or {}).get('id') == (run['head_repository'] or {}).get('id')]

    def annotations(job):
        found = json.loads(gh(f'{repository}/check-runs/{job["id"]}/annotations'))
        return [annotation['message'] or '' for annotation in found]

    reason = reason_to_leave(run, jobs, annotations, max(same, default=run['id']))
    if reason:
        print(f'Left as it is: {reason}')
    elif os.environ.get('DRY_RUN'):
        print('Would run the missing jobs again')
    else:
        gh('--method', 'POST', f'{repository}/actions/runs/{run["id"]}/rerun-failed-jobs')
        print('Running the missing jobs again')


if __name__ == '__main__':
    main()
