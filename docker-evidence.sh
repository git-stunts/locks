set -u
python3 docs/studies/child-setpgid/probe.py --executable ./ad762cf/git-locks --label docker-ad762cf --repeat 3 | tail -1
python3 docs/studies/child-setpgid/probe.py --executable bin/git-locks --label docker-head --repeat 3 | tail -1
