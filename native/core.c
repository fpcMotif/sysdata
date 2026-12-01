// sysdata's native core: the parallel getattrlistbulk walker, the
// filesystem calls, and child processes with deadlines. Everything crosses
// to TypeScript as scalars, length-delimited strings, or call-scoped
// callbacks, so no memory ownership crosses the boundary.
#include <dirent.h>
#include <errno.h>
#include <fcntl.h>
#include <limits.h>
#include <math.h>
#include <poll.h>
#include <pthread.h>
#include <signal.h>
#include <spawn.h>
#include <stdatomic.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/attr.h>
#include <sys/vnode.h>
#include <sys/resource.h>
#include <sys/stat.h>
#include <sys/sysctl.h>
#include <sys/wait.h>
#include <time.h>
#include <unistd.h>
#include <mach/mach.h>
#include <mach-o/dyld.h>
#include <malloc/malloc.h>

extern char **environ;
extern int setiopolicy_np(int, int, int);

#define SD_MAX_PATH 1024
// The kernel prepares the whole buffer on every call, and most directories
// are small: a large buffer turns into seconds of system time.
#define SD_BULK_LEN (32 * 1024)

typedef void (*sd_text_cb)(const uint8_t *text, size_t len);
typedef void (*sd_entry_cb)(const uint8_t *path, size_t len, int32_t kind, double modified);
typedef void (*sd_size_cb)(const uint8_t *path, size_t len, double bytes);
typedef void (*sd_space_cb)(double footprint, double peak, double rss);
typedef void (*sd_run_cb)(int32_t status, bool timed_out, const uint8_t *text, size_t len);

static char *span_z(const uint8_t *p, size_t n, char *buf, size_t cap) {
  if (n >= cap) return NULL;
  if (n) memcpy(buf, p, n);
  buf[n] = 0;
  // An embedded NUL would let a path name something other than it says.
  if (memchr(buf, 0, n)) return NULL;
  return buf;
}
#define PATHZ(name, p, n)                         \
  char name##_buf[SD_MAX_PATH];                   \
  char *name = span_z(p, n, name##_buf, SD_MAX_PATH)

// ---------------------------------------------------------------- strings map

typedef struct {
  char **keys;
  uint64_t *vals;
  size_t cap, len;
} smap;

static uint64_t hash_str(const char *s) {
  uint64_t h = 1469598103934665603ULL;
  for (; *s; s++) h = (h ^ (uint8_t)*s) * 1099511628211ULL;
  return h;
}

static void smap_free(smap *m) {
  for (size_t i = 0; i < m->cap; i++) free(m->keys[i]);
  free(m->keys);
  free(m->vals);
  memset(m, 0, sizeof *m);
}

static size_t smap_slot(const smap *m, const char *k) {
  size_t i = hash_str(k) & (m->cap - 1);
  while (m->keys[i] && strcmp(m->keys[i], k) != 0) i = (i + 1) & (m->cap - 1);
  return i;
}

static bool smap_get(const smap *m, const char *k, uint64_t *out) {
  if (!m->cap) return false;
  size_t i = smap_slot(m, k);
  if (!m->keys[i]) return false;
  if (out) *out = m->vals[i];
  return true;
}

// Keeps the first value for a key.
static void smap_put(smap *m, const char *k, uint64_t v) {
  if ((m->len + 1) * 10 >= m->cap * 7) {
    smap old = *m;
    size_t cap = old.cap ? old.cap * 2 : 64;
    char **keys = calloc(cap, sizeof *keys);
    uint64_t *vals = calloc(cap, sizeof *vals);
    if (!keys || !vals) {
      free(keys);
      free(vals);
      return;
    }
    m->keys = keys;
    m->vals = vals;
    m->cap = cap;
    m->len = 0;
    for (size_t i = 0; i < old.cap; i++) {
      if (!old.keys[i]) continue;
      size_t s = smap_slot(m, old.keys[i]);
      m->keys[s] = old.keys[i];
      m->vals[s] = old.vals[i];
      m->len++;
    }
    free(old.keys);
    free(old.vals);
  }
  size_t i = smap_slot(m, k);
  if (m->keys[i]) return;
  char *key = strdup(k);
  if (!key) return;
  m->keys[i] = key;
  m->vals[i] = v;
  m->len++;
}

// ------------------------------------------------------------------- prepare

static atomic_bool prepared;

// Once per process, before the first walk: stop iCloud and File Provider
// placeholders from downloading (a scan must never fill the disk it is
// measuring) and raise the descriptor limit a GUI app starts with.
void sd_prepare(void) {
  if (atomic_exchange(&prepared, true)) return;
  // IOPOL_TYPE_VFS_MATERIALIZE_DATALESS_FILES, process scope, off.
  setiopolicy_np(3, 0, 1);
  struct rlimit lim;
  if (getrlimit(RLIMIT_NOFILE, &lim) == 0) {
    rlim_t want = 10240;
    lim.rlim_cur = lim.rlim_max < want ? lim.rlim_max : want;
    setrlimit(RLIMIT_NOFILE, &lim);
  }
}

// Past the performance cores the walkers only contend in the kernel: on an
// M4 Pro, 12 threads took three times as long as 8.
int32_t sd_thread_count(void) {
  const char *env = getenv("SYSDATA_THREADS");
  if (env) {
    long n = strtol(env, NULL, 10);
    if (n > 0 && n <= 256) return (int32_t)n;
  }
  int cores = 0;
  size_t len = sizeof cores;
  if (sysctlbyname("hw.perflevel0.physicalcpu", &cores, &len, NULL, 0) == 0 && cores > 0) return cores;
  long n = sysconf(_SC_NPROCESSORS_ONLN);
  if (n < 4) n = 4;
  if (n > 64) n = 64;
  return (int32_t)n;
}

// -------------------------------------------------------------- bulk listing

enum { K_FILE = 0, K_DIR = 1, K_OTHER = 2 };

typedef struct {
  const char *name;
  int kind;
  int32_t device;
  int64_t modified;
  uint64_t allocated;
} entry;

typedef struct {
  int fd;
  uint8_t *buf;
  struct attrlist req;
  size_t left, off;
} lister;

static void lister_init(lister *l, int fd, uint8_t *buf) {
  memset(l, 0, sizeof *l);
  l->fd = fd;
  l->buf = buf;
  l->req.bitmapcount = ATTR_BIT_MAP_COUNT;
  l->req.commonattr = ATTR_CMN_RETURNED_ATTRS | ATTR_CMN_NAME | ATTR_CMN_DEVID | ATTR_CMN_OBJTYPE |
                      ATTR_CMN_MODTIME | ATTR_CMN_ERROR;
  l->req.fileattr = ATTR_FILE_ALLOCSIZE;
}

#define RD(T, at) ({ T v_; memcpy(&v_, rec + (at), sizeof v_); v_; })

// Entries the kernel reports an error for are skipped, like an unreadable
// file in Finder's count.
static bool lister_next(lister *l, entry *e) {
  for (;;) {
    if (l->left == 0) {
      int n = getattrlistbulk(l->fd, &l->req, l->buf, SD_BULK_LEN, FSOPT_PACK_INVAL_ATTRS);
      if (n <= 0) {
        if (n < 0 && errno == EINTR) continue;
        return false;
      }
      l->left = (size_t)n;
      l->off = 0;
    }
    l->left--;
    if (l->off + 4 > SD_BULK_LEN) { l->left = 0; continue; }
    uint32_t length;
    memcpy(&length, l->buf + l->off, 4);
    if (length < 4 || l->off + length > SD_BULK_LEN) { l->left = 0; continue; }
    uint8_t *rec = l->buf + l->off;
    l->off += length;
    // Layout: length, returned set, error, name reference, device, type,
    // modification time, then the allocated size only for files.
    if (length < 60 || RD(uint32_t, 24) != 0) continue;
    int64_t name_off = (int64_t)RD(int32_t, 28) + 28;
    uint32_t name_len = RD(uint32_t, 32);
    if (name_len == 0 || name_off < 0 || (uint64_t)name_off + name_len > length) continue;
    char *name = (char *)rec + name_off;
    if (name[name_len - 1] != 0) continue;
    uint32_t type = RD(uint32_t, 40);
    uint32_t returned = RD(uint32_t, 16);
    bool has_size = (returned & ATTR_FILE_ALLOCSIZE) && length >= 68;
    e->name = name;
    e->kind = type == VREG ? K_FILE : type == VDIR ? K_DIR : K_OTHER;
    e->device = RD(int32_t, 36);
    e->modified = RD(int64_t, 44);
    int64_t alloc = has_size ? RD(int64_t, 60) : 0;
    e->allocated = alloc > 0 ? (uint64_t)alloc : 0;
    return true;
  }
}

static int open_dir_at(int parent, const char *path, bool nofollow) {
  return openat(parent, path, O_RDONLY | O_DIRECTORY | O_CLOEXEC | (nofollow ? O_NOFOLLOW : 0));
}

// -------------------------------------------------------------------- walker

typedef struct tree tree;
typedef struct node node;

struct tree {
  bool has_cutoff;
  int64_t cutoff;
  bool has_device;
  int32_t device;
  const smap *skip;
  bool skip_repositories;
  int32_t record_depth; // -1: no record
  smap *record;
  pthread_mutex_t record_mutex;
  pthread_mutex_t mutex;
  pthread_cond_t cond;
  bool ready;
  uint64_t total;
  int64_t newest;
  bool has_newest;
};

struct node {
  tree *t;
  node *parent;
  int fd;
  char *path;
  uint32_t depth;
  uint32_t pending;
  uint64_t own, subtree;
  int64_t newest;
  bool has_newest, repository;
};

static struct {
  pthread_once_t once;
  pthread_mutex_t queue_mutex;
  pthread_cond_t queue_cond;
  node **queue;
  size_t qlen, qcap;
  pthread_mutex_t tree_mutex;
  // Totals measured during the current scan, reused by the catch-all so
  // no tree is walked twice.
  smap known;
  pthread_mutex_t known_mutex;
  int threads;
} W = {.once = PTHREAD_ONCE_INIT,
       .queue_mutex = PTHREAD_MUTEX_INITIALIZER,
       .queue_cond = PTHREAD_COND_INITIALIZER,
       .tree_mutex = PTHREAD_MUTEX_INITIALIZER,
       .known_mutex = PTHREAD_MUTEX_INITIALIZER};

static void finish_node(node *n);

static void push(node *n) {
  pthread_mutex_lock(&W.queue_mutex);
  if (W.qlen == W.qcap) {
    size_t cap = W.qcap ? W.qcap * 2 : 1024;
    node **q = realloc(W.queue, cap * sizeof *q);
    if (!q) {
      pthread_mutex_unlock(&W.queue_mutex);
      finish_node(n);
      return;
    }
    W.queue = q;
    W.qcap = cap;
  }
  W.queue[W.qlen++] = n;
  pthread_mutex_unlock(&W.queue_mutex);
  pthread_cond_signal(&W.queue_cond);
}

static void put_record(tree *t, const char *path, uint64_t bytes) {
  pthread_mutex_lock(&t->record_mutex);
  smap_put(t->record, path, bytes);
  pthread_mutex_unlock(&t->record_mutex);
}

// One node's work is done; when it was the last below its parent, the
// subtree total climbs the tree, and the root reports to its tree.
static void finish_node(node *n) {
  pthread_mutex_lock(&W.tree_mutex);
  if (--n->pending != 0) {
    pthread_mutex_unlock(&W.tree_mutex);
    return;
  }
  for (;;) {
    tree *t = n->t;
    uint64_t total = n->own + n->subtree;
    if (t->record && (int32_t)n->depth <= t->record_depth && total > 0 && !n->repository)
      put_record(t, n->path, total);
    node *parent = n->parent;
    bool has_newest = n->has_newest;
    int64_t newest = n->newest;
    if (n->fd >= 0) close(n->fd);
    free(n->path);
    free(n);
    if (parent) {
      parent->subtree += total;
      if (has_newest && (!parent->has_newest || newest > parent->newest)) {
        parent->newest = newest;
        parent->has_newest = true;
      }
      if (--parent->pending != 0) {
        pthread_mutex_unlock(&W.tree_mutex);
        return;
      }
      n = parent;
      continue;
    }
    pthread_mutex_unlock(&W.tree_mutex);
    pthread_mutex_lock(&t->mutex);
    t->total = total;
    t->newest = newest;
    t->has_newest = has_newest;
    t->ready = true;
    pthread_cond_signal(&t->cond);
    pthread_mutex_unlock(&t->mutex);
    return;
  }
}

static char *join(const char *parent, const char *name) {
  size_t a = strlen(parent), b = strlen(name);
  if (a + 1 + b >= SD_MAX_PATH) return NULL;
  char *out = malloc(a + b + 2);
  if (!out) return NULL;
  memcpy(out, parent, a);
  out[a] = '/';
  memcpy(out + a + 1, name, b + 1);
  return out;
}

static const char *base_name(const char *path) {
  const char *slash = strrchr(path, '/');
  return slash ? slash + 1 : path;
}

static void process(node *n, uint8_t *scratch) {
  tree *t = n->t;
  // The root arrives opened; children open relative to their parent's
  // still-open descriptor, so the kernel never re-resolves a full path.
  if (n->fd < 0) {
    n->fd = open_dir_at(n->parent->fd, base_name(n->path), true);
    if (n->fd < 0) {
      finish_node(n);
      return;
    }
  }
  char **subs = NULL;
  size_t nsubs = 0, capsubs = 0;
  uint64_t own = 0;
  int64_t newest = 0;
  bool has_newest = false, repository = false;
  lister l;
  lister_init(&l, n->fd, scratch);
  entry e;
  while (lister_next(&l, &e)) {
    if (t->skip_repositories && strcmp(e.name, ".git") == 0) {
      repository = true;
      continue;
    }
    if (e.kind == K_FILE) {
      if (t->has_cutoff && e.modified > t->cutoff) continue;
      own += e.allocated;
      if (!has_newest || e.modified > newest) newest = e.modified;
      has_newest = true;
    } else if (e.kind == K_DIR) {
      if (t->has_device && e.device != t->device) continue;
      char *child = join(n->path, e.name);
      if (!child) continue;
      if (t->skip && smap_get(t->skip, child, NULL)) {
        free(child);
        continue;
      }
      uint64_t known;
      pthread_mutex_lock(&W.known_mutex);
      bool found = smap_get(&W.known, child, &known);
      pthread_mutex_unlock(&W.known_mutex);
      if (found) {
        // Measured earlier in this scan: add its total, no walk.
        own += known;
        if (t->record && (int32_t)n->depth < t->record_depth && known > 0) put_record(t, child, known);
        free(child);
        continue;
      }
      if (nsubs == capsubs) {
        size_t cap = capsubs ? capsubs * 2 : 16;
        char **s = realloc(subs, cap * sizeof *s);
        if (!s) {
          free(child);
          continue;
        }
        subs = s;
        capsubs = cap;
      }
      subs[nsubs++] = child;
    }
  }
  n->own = own;
  n->newest = newest;
  n->has_newest = has_newest;
  n->repository = repository;
  if (repository) {
    // A git repository is source a person cares about; the catch-all
    // must not offer it as one blob.
    n->own = 0;
    n->has_newest = false;
    for (size_t i = 0; i < nsubs; i++) free(subs[i]);
    free(subs);
    finish_node(n);
    return;
  }
  for (size_t i = 0; i < nsubs; i++) {
    node *c = calloc(1, sizeof *c);
    if (!c) {
      free(subs[i]);
      continue;
    }
    c->t = t;
    c->parent = n;
    c->fd = -1;
    c->path = subs[i];
    c->depth = n->depth + 1;
    c->pending = 1;
    pthread_mutex_lock(&W.tree_mutex);
    n->pending++;
    pthread_mutex_unlock(&W.tree_mutex);
    push(c);
  }
  free(subs);
  finish_node(n);
}

static void *worker(void *arg) {
  (void)arg;
  uint8_t scratch[SD_BULK_LEN];
  for (;;) {
    pthread_mutex_lock(&W.queue_mutex);
    while (W.qlen == 0) pthread_cond_wait(&W.queue_cond, &W.queue_mutex);
    node *n = W.queue[--W.qlen];
    pthread_mutex_unlock(&W.queue_mutex);
    process(n, scratch);
  }
  return NULL;
}

// The workers live for the process: every scan, and every thread that
// measures, shares one pool.
static void start_pool(void) {
  sd_prepare();
  W.threads = sd_thread_count();
  pthread_attr_t attr;
  pthread_attr_init(&attr);
  pthread_attr_setstacksize(&attr, 512 * 1024);
  pthread_attr_setdetachstate(&attr, PTHREAD_CREATE_DETACHED);
  for (int i = 0; i < W.threads; i++) {
    pthread_t th;
    pthread_create(&th, &attr, worker, NULL);
  }
  pthread_attr_destroy(&attr);
}

static uint64_t walk_tree(const char *path, tree *t) {
  pthread_once(&W.once, start_pool);
  int fd = open(path, O_RDONLY | O_DIRECTORY | O_CLOEXEC);
  if (fd < 0) return 0;
  node *root = calloc(1, sizeof *root);
  char *owned = strdup(path);
  if (!root || !owned) {
    free(root);
    free(owned);
    close(fd);
    return 0;
  }
  pthread_mutex_init(&t->mutex, NULL);
  pthread_cond_init(&t->cond, NULL);
  pthread_mutex_init(&t->record_mutex, NULL);
  root->t = t;
  root->fd = fd;
  root->path = owned;
  root->pending = 1;
  push(root);
  pthread_mutex_lock(&t->mutex);
  while (!t->ready) pthread_cond_wait(&t->cond, &t->mutex);
  pthread_mutex_unlock(&t->mutex);
  pthread_mutex_destroy(&t->mutex);
  pthread_cond_destroy(&t->cond);
  pthread_mutex_destroy(&t->record_mutex);
  return t->total;
}

static _Thread_local double last_newest = -1;

static void remember(const char *path, uint64_t bytes) {
  pthread_mutex_lock(&W.known_mutex);
  smap_put(&W.known, path, bytes);
  pthread_mutex_unlock(&W.known_mutex);
}

// Allocated bytes under `path`; a regular file is its own size and a
// missing path is zero. Symlinks are never followed inside. A negative
// cutoff counts every file; otherwise only files modified at or before it.
// The newest file's time is left for `sd_last_newest`, -1 when none.
double sd_measure(const uint8_t *p, size_t n, double cutoff, bool remember_total) {
  last_newest = -1;
  PATHZ(path, p, n);
  if (!path) return 0;
  struct stat st;
  if (stat(path, &st) != 0) return 0;
  if (S_ISREG(st.st_mode)) {
    if (cutoff >= 0 && st.st_mtimespec.tv_sec > (int64_t)cutoff) return 0;
    last_newest = (double)st.st_mtimespec.tv_sec;
    return (double)(st.st_blocks > 0 ? st.st_blocks : 0) * 512.0;
  }
  if (!S_ISDIR(st.st_mode)) return 0;
  tree t = {.record_depth = -1};
  if (cutoff >= 0) {
    t.has_cutoff = true;
    t.cutoff = (int64_t)cutoff;
  }
  uint64_t total = walk_tree(path, &t);
  if (t.has_newest) last_newest = (double)t.newest;
  if (remember_total && cutoff < 0) remember(path, total);
  return (double)total;
}

double sd_last_newest(void) { return last_newest; }

void sd_known_clear(void) {
  pthread_mutex_lock(&W.known_mutex);
  smap_free(&W.known);
  pthread_mutex_unlock(&W.known_mutex);
  pthread_mutex_lock(&W.queue_mutex);
  if (W.qlen == 0) {
    free(W.queue);
    W.queue = NULL;
    W.qcap = 0;
  }
  pthread_mutex_unlock(&W.queue_mutex);
  malloc_zone_pressure_relief(NULL, 0);
}

// Totals of every directory under `root` down to `max_depth` levels, from
// one walk that stays on the root's volume and never enters `skip` (paths
// separated by NUL) or a git repository. Known totals count without a walk.
void sd_dir_sizes(const uint8_t *p, size_t n, int32_t max_depth, const uint8_t *skip, size_t skip_len,
                  sd_size_cb cb) {
  PATHZ(root, p, n);
  if (!root) return;
  struct stat st;
  if (stat(root, &st) != 0) return;
  smap skipset = {0};
  size_t at = 0;
  while (at < skip_len) {
    const uint8_t *end = memchr(skip + at, 0, skip_len - at);
    size_t len = end ? (size_t)(end - (skip + at)) : skip_len - at;
    if (len > 0 && len < SD_MAX_PATH) {
      char buf[SD_MAX_PATH];
      memcpy(buf, skip + at, len);
      buf[len] = 0;
      smap_put(&skipset, buf, 0);
    }
    at += len + 1;
  }
  smap record = {0};
  tree t = {.has_device = true,
            .device = st.st_dev,
            .skip = &skipset,
            .skip_repositories = true,
            .record_depth = max_depth,
            .record = &record};
  walk_tree(root, &t);
  for (size_t i = 0; i < record.cap; i++)
    if (record.keys[i]) cb((const uint8_t *)record.keys[i], strlen(record.keys[i]), (double)record.vals[i]);
  smap_free(&record);
  smap_free(&skipset);
}

// ------------------------------------------------------------------ listings

typedef struct {
  char *path;
  int kind;
  int64_t modified;
} child;

static int by_path(const void *a, const void *b) {
  return strcmp(((const child *)a)->path, ((const child *)b)->path);
}

// Direct children, hidden ones included, sorted by path. Kinds: 0 file,
// 1 directory, 2 anything else; symlinks are never followed.
void sd_children(const uint8_t *p, size_t n, sd_entry_cb cb) {
  PATHZ(dir, p, n);
  if (!dir) return;
  int fd = open(dir, O_RDONLY | O_DIRECTORY | O_CLOEXEC);
  if (fd < 0) return;
  uint8_t scratch[SD_BULK_LEN];
  child *list = NULL;
  size_t len = 0, cap = 0;
  lister l;
  lister_init(&l, fd, scratch);
  entry e;
  while (lister_next(&l, &e)) {
    char *path = join(dir, e.name);
    if (!path) continue;
    if (len == cap) {
      size_t c = cap ? cap * 2 : 32;
      child *nl = realloc(list, c * sizeof *nl);
      if (!nl) {
        free(path);
        break;
      }
      list = nl;
      cap = c;
    }
    list[len++] = (child){path, e.kind, e.modified};
  }
  close(fd);
  if (len) qsort(list, len, sizeof *list, by_path);
  for (size_t i = 0; i < len; i++) {
    cb((const uint8_t *)list[i].path, strlen(list[i].path), list[i].kind, (double)list[i].modified);
    free(list[i].path);
  }
  free(list);
}

static int by_str(const void *a, const void *b) {
  return strcmp(*(const char *const *)a, *(const char *const *)b);
}

void sd_subdirectories(const uint8_t *p, size_t n, sd_text_cb cb) {
  PATHZ(dir, p, n);
  if (!dir) return;
  int fd = open(dir, O_RDONLY | O_DIRECTORY | O_CLOEXEC);
  if (fd < 0) return;
  uint8_t scratch[SD_BULK_LEN];
  char **list = NULL;
  size_t len = 0, cap = 0;
  lister l;
  lister_init(&l, fd, scratch);
  entry e;
  while (lister_next(&l, &e)) {
    if (e.kind != K_DIR) continue;
    char *path = join(dir, e.name);
    if (!path) continue;
    if (len == cap) {
      size_t c = cap ? cap * 2 : 32;
      char **nl = realloc(list, c * sizeof *nl);
      if (!nl) {
        free(path);
        break;
      }
      list = nl;
      cap = c;
    }
    list[len++] = path;
  }
  close(fd);
  if (len) qsort(list, len, sizeof *list, by_str);
  for (size_t i = 0; i < len; i++) {
    cb((const uint8_t *)list[i], strlen(list[i]));
    free(list[i]);
  }
  free(list);
}

static bool is_build_target(const char *name) {
  static const char *const targets[] = {
      "node_modules", ".build",   "Pods",          "DerivedData", ".next",   ".nuxt",
      ".svelte-kit",  ".astro",   ".angular",      ".turbo",      ".parcel-cache",
      ".expo",        "target",   ".venv",         ".gradle",
  };
  for (size_t i = 0; i < sizeof targets / sizeof *targets; i++)
    if (strcmp(name, targets[i]) == 0) return true;
  return false;
}

double sd_project_modified(const uint8_t *p, size_t n) {
  PATHZ(project, p, n);
  if (!project) return -1;
  bool has_newest = false;
  int64_t newest = 0;
  char idx[SD_MAX_PATH];
  int w = snprintf(idx, sizeof idx, "%s/.git/index", project);
  if (w > 0 && (size_t)w < sizeof idx) {
    struct stat st;
    if (lstat(idx, &st) == 0) {
      newest = st.st_mtimespec.tv_sec;
      has_newest = true;
    }
  }
  size_t qcap = 64, qlen = 0;
  char **queue = malloc(qcap * sizeof *queue);
  if (!queue) return has_newest ? (double)newest : -1;
  char *root = strdup(project);
  if (!root) {
    free(queue);
    return has_newest ? (double)newest : -1;
  }
  queue[qlen++] = root;
  uint8_t scratch[SD_BULK_LEN];
  size_t seen = 0;
  while (qlen > 0 && seen <= 20000) {
    char *dir = queue[--qlen];
    int fd = open(dir, O_RDONLY | O_DIRECTORY | O_CLOEXEC);
    if (fd >= 0) {
      lister l;
      lister_init(&l, fd, scratch);
      entry e;
      while (lister_next(&l, &e)) {
        seen++;
        if (seen > 20000) break;
        if (strcmp(e.name, ".git") == 0 || is_build_target(e.name)) continue;
        if (e.kind == K_DIR) {
          char *path = join(dir, e.name);
          if (!path) continue;
          if (qlen == qcap) {
            size_t nc = qcap * 2;
            char **nq = realloc(queue, nc * sizeof *nq);
            if (!nq) {
              free(path);
              continue;
            }
            queue = nq;
            qcap = nc;
          }
          queue[qlen++] = path;
        } else if (e.kind == K_FILE && (!has_newest || e.modified > newest)) {
          newest = e.modified;
          has_newest = true;
        }
      }
      close(fd);
    }
    free(dir);
  }
  while (qlen > 0) free(queue[--qlen]);
  free(queue);
  return has_newest ? (double)newest : -1;
}

// The folder opens for listing. `~/Library/Safari` refuses without Full
// Disk Access instead of prompting, so asking costs nothing.
bool sd_can_list(const uint8_t *p, size_t n) {
  PATHZ(dir, p, n);
  if (!dir) return false;
  int fd = open(dir, O_RDONLY | O_DIRECTORY | O_CLOEXEC);
  if (fd < 0) return false;
  close(fd);
  return true;
}

// Newest modification among `dir` and its direct files, -1 when missing.
double sd_shallow_modified(const uint8_t *p, size_t n) {
  PATHZ(dir, p, n);
  if (!dir) return -1;
  struct stat st;
  if (stat(dir, &st) != 0) return -1;
  int64_t newest = st.st_mtimespec.tv_sec;
  int fd = open(dir, O_RDONLY | O_DIRECTORY | O_CLOEXEC);
  if (fd < 0) return (double)newest;
  uint8_t scratch[SD_BULK_LEN];
  lister l;
  lister_init(&l, fd, scratch);
  entry e;
  while (lister_next(&l, &e))
    if (e.kind == K_FILE && e.modified > newest) newest = e.modified;
  close(fd);
  return (double)newest;
}

// ------------------------------------------------------------- stat and co.

// -1 missing, 0 regular file, 1 directory, 2 symlink (only without
// `follow`), 3 anything else.
int32_t sd_kind(const uint8_t *p, size_t n, bool follow) {
  PATHZ(path, p, n);
  if (!path) return -1;
  struct stat st;
  if ((follow ? stat(path, &st) : lstat(path, &st)) != 0) return -1;
  if (S_ISREG(st.st_mode)) return 0;
  if (S_ISDIR(st.st_mode)) return 1;
  if (S_ISLNK(st.st_mode)) return 2;
  return 3;
}

// lstat's mode bits, -1 when missing.
int32_t sd_mode(const uint8_t *p, size_t n) {
  PATHZ(path, p, n);
  struct stat st;
  if (!path || lstat(path, &st) != 0) return -1;
  return st.st_mode;
}

// Device of the path itself, not following a final symlink; -1 missing.
double sd_device(const uint8_t *p, size_t n, bool follow) {
  PATHZ(path, p, n);
  struct stat st;
  if (!path || (follow ? stat(path, &st) : lstat(path, &st)) != 0) return -1;
  return (double)(uint32_t)st.st_dev;
}

// stat's modification time in seconds, -1 missing.
double sd_mtime(const uint8_t *p, size_t n) {
  PATHZ(path, p, n);
  struct stat st;
  if (!path || stat(path, &st) != 0) return -1;
  return (double)st.st_mtimespec.tv_sec;
}

// File flags macOS uses to protect data even from root.
bool sd_is_flag_protected(const uint8_t *p, size_t n) {
  PATHZ(path, p, n);
  struct stat st;
  if (!path || lstat(path, &st) != 0) return true;
  return (st.st_flags & (SF_RESTRICTED | SF_IMMUTABLE)) != 0;
}

// Exists, and this user cannot unlink it from its parent.
bool sd_needs_root(const uint8_t *p, size_t n) {
  PATHZ(path, p, n);
  if (!path) return true;
  struct stat st;
  if (lstat(path, &st) != 0) return false;
  char *slash = strrchr(path, '/');
  if (!slash) return true;
  if (slash == path) return access("/", W_OK) != 0;
  *slash = 0;
  return access(path, W_OK) != 0;
}

void sd_realpath(const uint8_t *p, size_t n, sd_text_cb cb) {
  PATHZ(path, p, n);
  if (!path) return;
  char out[PATH_MAX];
  if (realpath(path, out)) cb((const uint8_t *)out, strlen(out));
}

void sd_confstr(int32_t name, sd_text_cb cb) {
  char buf[SD_MAX_PATH];
  size_t len = confstr(name, buf, sizeof buf);
  if (len > 1 && len <= sizeof buf) cb((const uint8_t *)buf, len - 1);
}

void sd_executable_path(sd_text_cb cb) {
  char buf[PATH_MAX];
  uint32_t size = sizeof buf;
  if (_NSGetExecutablePath(buf, &size) == 0) {
    char real[PATH_MAX];
    const char *out = realpath(buf, real) ? real : buf;
    cb((const uint8_t *)out, strlen(out));
  }
}

// The whole file, nothing when it is missing or longer than `limit`.
void sd_read_file(const uint8_t *p, size_t n, double limit, sd_text_cb cb) {
  PATHZ(path, p, n);
  if (!path) return;
  int fd = open(path, O_RDONLY | O_CLOEXEC);
  if (fd < 0) return;
  size_t cap = 16384, len = 0;
  uint8_t *buf = malloc(cap);
  bool ok = buf != NULL;
  while (ok) {
    if (len == cap) {
      uint8_t *nb = realloc(buf, cap * 2);
      if (!nb) { ok = false; break; }
      buf = nb;
      cap *= 2;
    }
    ssize_t r = read(fd, buf + len, cap - len);
    if (r < 0 && errno == EINTR) continue;
    if (r < 0) { ok = false; break; }
    if (r == 0) break;
    len += (size_t)r;
    if ((double)len > limit) { ok = false; break; }
  }
  close(fd);
  if (ok) cb(buf, len);
  free(buf);
}

// --------------------------------------------------------------- mutations

int32_t sd_unlink(const uint8_t *p, size_t n) {
  PATHZ(path, p, n);
  if (!path) return EINVAL;
  return unlink(path) == 0 ? 0 : errno;
}

int32_t sd_rmdir(const uint8_t *p, size_t n) {
  PATHZ(path, p, n);
  if (!path) return EINVAL;
  return rmdir(path) == 0 ? 0 : errno;
}

// Deletes a tree. Symlinks are unlinked, never followed: each directory is
// opened relative to its parent with O_NOFOLLOW, so a swapped-in link
// cannot redirect the walk.
static int remove_at(int parent, const char *name, bool is_dir) {
  if (!is_dir) return unlinkat(parent, name, 0) == 0 ? 0 : errno;
  int fd = open_dir_at(parent, name, true);
  if (fd < 0) return errno == ENOTDIR || errno == ELOOP ? (unlinkat(parent, name, 0) == 0 ? 0 : errno) : errno;
  DIR *d = fdopendir(fd);
  if (!d) {
    close(fd);
    return errno;
  }
  int err = 0;
  struct dirent *de;
  while ((de = readdir(d))) {
    if (strcmp(de->d_name, ".") == 0 || strcmp(de->d_name, "..") == 0) continue;
    bool sub = de->d_type == DT_DIR;
    if (de->d_type == DT_UNKNOWN) {
      struct stat st;
      sub = fstatat(fd, de->d_name, &st, AT_SYMLINK_NOFOLLOW) == 0 && S_ISDIR(st.st_mode);
    }
    err = remove_at(fd, de->d_name, sub);
    if (err) break;
  }
  closedir(d);
  if (err) return err;
  return unlinkat(parent, name, AT_REMOVEDIR) == 0 ? 0 : errno;
}

int32_t sd_remove_tree(const uint8_t *p, size_t n) {
  PATHZ(path, p, n);
  if (!path || path[0] != '/') return EINVAL;
  struct stat st;
  if (lstat(path, &st) != 0) return errno;
  char parent[SD_MAX_PATH];
  strcpy(parent, path);
  char *slash = strrchr(parent, '/');
  const char *name = path + (slash - parent) + 1;
  if (slash == parent) strcpy(parent, "/");
  else *slash = 0;
  int pfd = open(parent, O_RDONLY | O_DIRECTORY | O_CLOEXEC);
  if (pfd < 0) return errno;
  int err = remove_at(pfd, name, S_ISDIR(st.st_mode));
  close(pfd);
  return err;
}

// `mkdir -p`. Existing directories are fine.
int32_t sd_make_path(const uint8_t *p, size_t n) {
  PATHZ(path, p, n);
  if (!path) return EINVAL;
  size_t len = strlen(path);
  for (size_t i = 1; i <= len; i++) {
    if (i < len && path[i] != '/') continue;
    char saved = path[i];
    path[i] = 0;
    int rc = mkdir(path, 0755);
    path[i] = saved;
    if (rc != 0 && errno != EEXIST) return errno;
  }
  return 0;
}

// Readers see the old file or the complete new one, never a torn write.
int32_t sd_publish_file(const uint8_t *p, size_t n, const uint8_t *data, size_t len) {
  PATHZ(path, p, n);
  if (!path) return EINVAL;
  char tmp[SD_MAX_PATH + 32];
  snprintf(tmp, sizeof tmp, "%s.%d.tmp", path, getpid());
  int fd = open(tmp, O_WRONLY | O_CREAT | O_TRUNC | O_EXCL | O_CLOEXEC, 0600);
  if (fd < 0) return errno;
  size_t at = 0;
  while (at < len) {
    ssize_t w = write(fd, data + at, len - at);
    if (w < 0 && errno == EINTR) continue;
    if (w <= 0) {
      int err = errno;
      close(fd);
      unlink(tmp);
      return err ? err : EIO;
    }
    at += (size_t)w;
  }
  fsync(fd);
  close(fd);
  if (rename(tmp, path) != 0) {
    int err = errno;
    unlink(tmp);
    return err;
  }
  return 0;
}

int32_t sd_symlink(const uint8_t *t, size_t tn, const uint8_t *l, size_t ln) {
  PATHZ(target, t, tn);
  PATHZ(link, l, ln);
  if (!target || !link) return EINVAL;
  return symlink(target, link) == 0 ? 0 : errno;
}

void sd_make_temp_dir(sd_text_cb cb) {
  char tmpl[] = "/tmp/sysdata-test-XXXXXX";
  if (!mkdtemp(tmpl)) return;
  char real[PATH_MAX];
  const char *out = realpath(tmpl, real) ? real : tmpl;
  cb((const uint8_t *)out, strlen(out));
}

// --------------------------------------------------------------------- time

double sd_now(void) { return (double)time(NULL); }

double sd_monotonic_ms(void) {
  struct timespec ts;
  clock_gettime(CLOCK_MONOTONIC, &ts);
  return (double)ts.tv_sec * 1000.0 + (double)ts.tv_nsec / 1e6;
}

void sd_mem_info(sd_space_cb cb) {
  task_vm_info_data_t info;
  mach_msg_type_number_t count = TASK_VM_INFO_COUNT;
  if (task_info(mach_task_self(), TASK_VM_INFO, (task_info_t)&info, &count) == KERN_SUCCESS) {
    cb((double)info.phys_footprint, (double)info.ledger_phys_footprint_peak, (double)info.resident_size);
  } else {
    cb(0, 0, 0);
  }
}

// ----------------------------------------------------------------- processes

static size_t split_nul(const uint8_t *p, size_t n, char ***out) {
  size_t count = 0;
  for (size_t i = 0; i < n; i++) if (p[i] == 0) count++;
  if (n && p[n - 1] != 0) count++;
  char **v = calloc(count + 1, sizeof *v);
  if (!v) return 0;
  size_t at = 0, k = 0;
  while (at < n && k < count) {
    const uint8_t *end = memchr(p + at, 0, n - at);
    size_t len = end ? (size_t)(end - (p + at)) : n - at;
    v[k] = malloc(len + 1);
    if (!v[k]) break;
    memcpy(v[k], p + at, len);
    v[k][len] = 0;
    k++;
    at += len + 1;
  }
  *out = v;
  return k;
}

static void free_vec(char **v) {
  if (!v) return;
  for (char **i = v; *i; i++) free(*i);
  free(v);
}

typedef struct {
  uint8_t *data;
  size_t len, cap;
} bytes_buf;

static void buf_read(int fd, bytes_buf *b, bool *eof) {
  for (;;) {
    if (b->cap - b->len < 16384) {
      size_t cap = b->cap ? b->cap * 2 : 32768;
      uint8_t *nd = realloc(b->data, cap);
      if (!nd) { *eof = true; return; }
      b->data = nd;
      b->cap = cap;
    }
    ssize_t r = read(fd, b->data + b->len, b->cap - b->len);
    if (r < 0 && errno == EINTR) continue;
    if (r < 0) {
      if (errno != EAGAIN) *eof = true;
      return;
    }
    if (r == 0) { *eof = true; return; }
    b->len += (size_t)r;
  }
}

// Runs argv (NUL-separated, argv[0] an absolute program path) with stdin at
// /dev/null and only the given environment (NUL-separated KEY=VALUE),
// collecting stdout, and stderr too with `merge_stderr`. Past `timeout_ms`
// the child is killed and its output so far is returned, without waiting
// for grandchildren that still hold the pipe. posix_spawn, not fork: this
// process runs walker and Foundation threads.
void sd_run(const uint8_t *argv_p, size_t argv_n, const uint8_t *env_p, size_t env_n, bool merge_stderr,
            double timeout_ms, sd_run_cb cb) {
  char **argv = NULL, **envp = NULL;
  if (split_nul(argv_p, argv_n, &argv) == 0) {
    free_vec(argv);
    cb(127, false, (const uint8_t *)"", 0);
    return;
  }
  split_nul(env_p, env_n, &envp);
  int pipefd[2];
  if (pipe(pipefd) != 0) {
    free_vec(argv);
    free_vec(envp);
    cb(127, false, (const uint8_t *)"", 0);
    return;
  }
  fcntl(pipefd[0], F_SETFL, O_NONBLOCK);
  posix_spawn_file_actions_t fa;
  posix_spawn_file_actions_init(&fa);
  posix_spawn_file_actions_addopen(&fa, 0, "/dev/null", O_RDONLY, 0);
  posix_spawn_file_actions_adddup2(&fa, pipefd[1], 1);
  if (merge_stderr) posix_spawn_file_actions_adddup2(&fa, pipefd[1], 2);
  else posix_spawn_file_actions_addopen(&fa, 2, "/dev/null", O_WRONLY, 0);
  posix_spawnattr_t attr;
  posix_spawnattr_init(&attr);
  // Only 0, 1 and 2 reach the child, whatever other threads have open.
  posix_spawnattr_setflags(&attr, POSIX_SPAWN_CLOEXEC_DEFAULT | POSIX_SPAWN_SETSIGDEF | POSIX_SPAWN_SETSIGMASK);
  sigset_t all, none;
  sigfillset(&all);
  sigemptyset(&none);
  posix_spawnattr_setsigdefault(&attr, &all);
  posix_spawnattr_setsigmask(&attr, &none);
  pid_t pid;
  int rc = posix_spawn(&pid, argv[0], &fa, &attr, argv, envp ? envp : environ);
  posix_spawn_file_actions_destroy(&fa);
  posix_spawnattr_destroy(&attr);
  close(pipefd[1]);
  free_vec(argv);
  free_vec(envp);
  if (rc != 0) {
    close(pipefd[0]);
    cb(127, false, (const uint8_t *)"", 0);
    return;
  }
  bytes_buf out = {0};
  bool eof = false, timed_out = false, exited = false;
  int status = 0;
  double deadline = sd_monotonic_ms() + timeout_ms;
  while (!exited) {
    double left = deadline - sd_monotonic_ms();
    if (left <= 0) {
      timed_out = true;
      kill(pid, SIGKILL);
      while (waitpid(pid, &status, 0) < 0 && errno == EINTR) {}
      exited = true;
      break;
    }
    if (!eof) {
      struct pollfd pfd = {.fd = pipefd[0], .events = POLLIN};
      int wait = left < 50 ? (int)left + 1 : 50;
      if (poll(&pfd, 1, wait) > 0) buf_read(pipefd[0], &out, &eof);
    } else {
      usleep(5000);
    }
    pid_t r = waitpid(pid, &status, WNOHANG);
    if (r == pid) exited = true;
    else if (r < 0 && errno != EINTR) exited = true;
  }
  // Whatever the pipe still holds, now that the child is gone.
  if (!eof) buf_read(pipefd[0], &out, &eof);
  close(pipefd[0]);
  int32_t code = WIFEXITED(status) ? WEXITSTATUS(status) : WIFSIGNALED(status) ? -WTERMSIG(status) : -1;
  cb(code, timed_out, out.data ? out.data : (const uint8_t *)"", out.len);
  free(out.data);
}
