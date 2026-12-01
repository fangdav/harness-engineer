import importlib
import pkgutil


def discover():
    """Every module in this package that has a build() function is a report."""
    found = {}
    for info in pkgutil.iter_modules(__path__):
        module = importlib.import_module(f"{__name__}.{info.name}")
        if hasattr(module, "build"):
            found[info.name] = module
    return found
