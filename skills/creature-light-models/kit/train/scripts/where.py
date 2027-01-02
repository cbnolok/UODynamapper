"""Where things lie: KIT is the kit's folder, TRUTH its eight rendered bodies with the right answer. MARKER: while a file of that name exists, the scripts wait (it may name a process, "pid 123")."""
import os
KIT = os.path.abspath(os.path.dirname(os.path.abspath(__file__)) + '/../..'); TRUTH = KIT + '/data/truth'; MARKER = KIT + '/PAUSE'
