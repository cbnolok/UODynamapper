class _L:
    def info(s, *a): pass
    warning = error = debug = info
logger = _L()
