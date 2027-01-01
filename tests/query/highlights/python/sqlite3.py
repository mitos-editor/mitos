sqlite3.complete_statement("SELECT 1;")
#                           ^ @keyword
complete_statement("SELECT 1;")
#                   ^ @keyword
cur.execute("SELECT ?", "1")
#            ^ @keyword
cur.execute(sql, "SELECT 1")
#                 ^ @string
con.executemany("INSERT INTO t VALUES (?)", values)
#                ^ @keyword
cur.executescript("CREATE TABLE t(x);")
#                  ^ @keyword
