def source(): return 'tainted'
def sink(x): pass
def entry(flag):
    x = source()
    try:
        if flag: return x
        try:
            if flag: return x
            try:
                if flag: return x
                try:
                    if flag: return x
                    try:
                        if flag: return x
                        try:
                            if flag: return x
                            try:
                                if flag: return x
                                try:
                                    if flag: return x
                                    try:
                                        if flag: return x
                                        try:
                                            if flag: return x
                                            try:
                                                if flag: return x
                                                try:
                                                    if flag: return x
                                                    try:
                                                        if flag: return x
                                                        try:
                                                            if flag: return x
                                                            try:
                                                                if flag: return x
                                                                try:
                                                                    if flag: return x
                                                                    try:
                                                                        if flag: return x
                                                                        try:
                                                                            if flag: return x
                                                                            try:
                                                                                if flag: return x
                                                                                try:
                                                                                    if flag: return x
                                                                                    try:
                                                                                        if flag: return x
                                                                                        try:
                                                                                            if flag: return x
                                                                                            try:
                                                                                                if flag: return x
                                                                                                try:
                                                                                                    if flag: return x
                                                                                                    try:
                                                                                                        if flag: return x
                                                                                                        try:
                                                                                                            if flag: return x
                                                                                                            try:
                                                                                                                if flag: return x
                                                                                                                try:
                                                                                                                    if flag: return x
                                                                                                                    try:
                                                                                                                        if flag: return x
                                                                                                                        try:
                                                                                                                            if flag: return x
                                                                                                                            try:
                                                                                                                                if flag: return x
                                                                                                                                try:
                                                                                                                                    if flag: return x
                                                                                                                                    return x
                                                                                                                                finally:
                                                                                                                                    x = x
                                                                                                                            finally:
                                                                                                                                x = x
                                                                                                                        finally:
                                                                                                                            x = x
                                                                                                                    finally:
                                                                                                                        x = x
                                                                                                                finally:
                                                                                                                    x = x
                                                                                                            finally:
                                                                                                                x = x
                                                                                                        finally:
                                                                                                            x = x
                                                                                                    finally:
                                                                                                        x = x
                                                                                                finally:
                                                                                                    x = x
                                                                                            finally:
                                                                                                x = x
                                                                                        finally:
                                                                                            x = x
                                                                                    finally:
                                                                                        x = x
                                                                                finally:
                                                                                    x = x
                                                                            finally:
                                                                                x = x
                                                                        finally:
                                                                            x = x
                                                                    finally:
                                                                        x = x
                                                                finally:
                                                                    x = x
                                                            finally:
                                                                x = x
                                                        finally:
                                                            x = x
                                                    finally:
                                                        x = x
                                                finally:
                                                    x = x
                                            finally:
                                                x = x
                                        finally:
                                            x = x
                                    finally:
                                        x = x
                                finally:
                                    x = x
                            finally:
                                x = x
                        finally:
                            x = x
                    finally:
                        x = x
                finally:
                    x = x
            finally:
                x = x
        finally:
            x = x
    finally:
        x = x
def root(flag): sink(entry(flag))
