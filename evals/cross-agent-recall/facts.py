"""Print the cases as a list of facts for the writing agent."""
import json
import sys

for case in json.load(open(sys.argv[1])):
    print(f'- name "{case["name"]}": {case["fact"]}')
