MODELS = {}


def register(name):
    def wrap(fn):
        MODELS[name] = fn
        return fn

    return wrap
