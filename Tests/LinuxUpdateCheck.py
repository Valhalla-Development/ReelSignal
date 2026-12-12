#!/usr/bin/env python3
"""Exercise Linux update scheduling and notification behavior without a desktop."""
import ast
import pathlib
import types

source = pathlib.Path("Linux/reelsignal.py").read_text()
tree = ast.parse(source)
app = next(node for node in tree.body if isinstance(node, ast.ClassDef) and node.name == "ReelSignal")
names = {"initial_update_check", "periodic_update_check", "check_updates", "finish_update_check"}
methods = [node for node in app.body if isinstance(node, ast.FunctionDef) and node.name in names]
module = ast.fix_missing_locations(ast.Module(body=methods, type_ignores=[]))

class Notification:
    def __init__(self, title):
        self.title = title
    def set_body(self, body):
        self.body = body
    def set_default_action(self, action):
        self.action = action

class Thread:
    started = 0
    def __init__(self, **kwargs):
        pass
    def start(self):
        Thread.started += 1

namespace = {"Gio": types.SimpleNamespace(Notification=types.SimpleNamespace(new=Notification)),
             "threading": types.SimpleNamespace(Thread=Thread)}
exec(compile(module, "Linux/reelsignal.py", "exec"), namespace)

class App:
    def __init__(self):
        self.quitting = self.checking_updates = self.installing_update = self.settings = False
        self.panel = types.SimpleNamespace(get_visible=lambda: False)
        self.notified_update = None
        self.notifications = []
    def find_update(self):
        pass
    def send(self, *_):
        pass
    def send_notification(self, identifier, notification):
        self.notifications.append((identifier, notification))

for name in names:
    setattr(App, name, namespace[name])

app = App()
assert app.initial_update_check() is False and Thread.started == 1
app.periodic_update_check()
assert Thread.started == 1, "checks must not overlap"
app.finish_update_check("Update available", {"version": "1.2.3"})
assert len(app.notifications) == 1 and app.notifications[0][1].action == "app.updates"
app.finish_update_check("Update available", {"version": "1.2.3"})
assert len(app.notifications) == 1, "the same release should not notify twice"
app.periodic_update_check()
assert Thread.started == 2
app.finish_update_check("Update available", {"version": "1.2.4"})
assert len(app.notifications) == 2
app.installing_update = True
app.periodic_update_check()
assert Thread.started == 2, "checks must not interrupt installation"
app.quitting = True
assert app.periodic_update_check() is False
print("Linux update checks passed")
