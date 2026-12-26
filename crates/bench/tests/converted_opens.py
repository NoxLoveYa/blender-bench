"""Runs `blender/convert.py` as the app does and notes every file and folder that the script opens.

blender -b --factory-startup -P converted_opens.py -- <convert.py> <list to write> <the arguments of convert.py>
"""
import importlib.util
import sys

sys.dont_write_bytecode = True
script, noted, *arguments = sys.argv[sys.argv.index("--") + 1 :]
spec = importlib.util.spec_from_file_location("convert", script)
convert = importlib.util.module_from_spec(spec)
spec.loader.exec_module(convert)
opened = []


def note(event, args):
    """What goes by a path."""
    if event in {"open", "_winapi.CreateFile"} and isinstance(args[0], str):
        opened.append(args[0])


sys.addaudithook(note)
sys.argv = [sys.argv[0], "--", *arguments]
convert.main()
lines = "\n".join(opened)
with open(noted, "w", encoding="utf-8", errors="replace") as file:
    file.write(lines)
