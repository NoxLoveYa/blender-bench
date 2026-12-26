"""Runs `blender/convert.py` as the app does and notes every file and folder that is opened for it.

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


def open_part(folder, name, last):
    handle = real(folder, name, last)
    opened.append(convert.final_name(handle).removeprefix("\\\\?\\"))
    return handle


def note(event, args):
    """What goes by a path, so that no other way of opening is missed."""
    if event in {"open", "_winapi.CreateFile"} and isinstance(args[0], str):
        opened.append(args[0])


real, convert.open_part = convert.open_part, open_part
sys.addaudithook(note)
sys.argv = [sys.argv[0], "--", *arguments]
convert.main()
lines = "\n".join(opened)
with open(noted, "w", encoding="utf-8", errors="replace") as file:
    file.write(lines)
