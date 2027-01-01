/* Stands in for libgphoto2 in tests. A camera behaves as its port is told to with fake_set().
 *
 * What is declared here must match the headers of libgphoto2 2.5. */

#include <pthread.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

#define EXPORT __attribute__((visibility("default")))

typedef struct {
	char model[128];
	int status, port, speed[64], operations, file_operations, folder_operations;
	int usb_vendor, usb_product, usb_class, usb_subclass, usb_protocol;
	char library[1024], id[1024];
	int device_type, reserved[7];
} Abilities;

typedef struct { char name[128], folder[1024]; } Path;

typedef struct {
	int fields;
	char folder[256], label[256], description[256];
	int type, filesystem, access;
	uint64_t capacity, free, free_images;
} Storage;

/* What a port is told, and what happened on it. */
typedef struct Value { char name[32]; int value; struct Value *next; } Value;

typedef struct File {
	Path path;
	int photo, raw, told;
	double due;
	struct File *next;
} File;

typedef struct Port {
	char path[128];
	Value *values;
	File *files;
	struct Port *next;
} Port;

typedef void (*OnError)(void *context, const char *text, void *data);
typedef struct { OnError on_error; void *data; } Context;
typedef struct { char *data; unsigned long size; } Buffer;
typedef struct { Abilities abilities; Port *port; pthread_t owner; int open; } Camera;
typedef struct { Port *ports[16]; int count; } PortList;
typedef struct { Port *port; int target; } Widget;

static pthread_mutex_t lock = PTHREAD_MUTEX_INITIALIZER;
static Port *ports;

static double now(void)
{
	struct timespec t;
	clock_gettime(CLOCK_MONOTONIC, &t);
	return t.tv_sec + t.tv_nsec / 1e9;
}

static Port *port_at(const char *path)
{
	Port *port;
	pthread_mutex_lock(&lock);
	for (port = ports; port && strcmp(port->path, path); port = port->next)
		;
	if (!port) {
		port = calloc(1, sizeof *port);
		snprintf(port->path, sizeof port->path, "%s", path);
		port->next = ports;
		ports = port;
	}
	pthread_mutex_unlock(&lock);
	return port;
}

/* Adds to a value and returns what it was before. */
static int add(Port *port, const char *name, int change)
{
	Value *v;
	int before;
	pthread_mutex_lock(&lock);
	for (v = port->values; v && strcmp(v->name, name); v = v->next)
		;
	if (!v) {
		v = calloc(1, sizeof *v);
		snprintf(v->name, sizeof v->name, "%s", name);
		v->next = port->values;
		port->values = v;
	}
	before = v->value;
	v->value += change;
	pthread_mutex_unlock(&lock);
	return before;
}

static int get(Port *port, const char *name) { return add(port, name, 0); }

/* True as often as the value says. */
static int once_more(Port *port, const char *name)
{
	if (get(port, name) <= 0)
		return 0;
	add(port, name, -1);
	return 1;
}

EXPORT int fake_get(const char *path, const char *name) { return get(port_at(path), name); }

EXPORT void fake_set(const char *path, const char *name, int value)
{
	Port *port = port_at(path);
	add(port, name, value - get(port, name));
}

static int fail(Context *context, int code, const char *text)
{
	if (context && context->on_error && text)
		context->on_error(context, text, context->data);
	return code;
}

/* At the start of every call: is it allowed, and does the camera still answer? */
static int enter(Camera *camera, Context *context, const char *hang)
{
	Port *port = camera->port;
	if (!camera->open)
		return -2;
	if (!pthread_equal(camera->owner, pthread_self()))
		add(port, "wrong thread", 1);
	while (get(port, hang) && !get(port, "gone"))
		usleep(1000);
	if (get(port, "gone"))
		return fail(context, get(port, "gone"), "Could not find the requested device");
	return 0;
}

/* That it exists says that cameras may be opened on several threads at a time. */
EXPORT void gpi_libltdl_lock(void) {}

/* Models */

static const Abilities models[] = {
	{ .model = "On a serial port", .port = 1, .usb_vendor = 0x04a9, .usb_product = 1 },
	{ .model = "USB PTP Class Camera", .port = 4, .operations = 1, .usb_class = 6,
	  .usb_subclass = 1, .usb_protocol = 1 },
	{ .model = "Fake EOS", .port = 4, .operations = 9, .usb_vendor = 0x04a9, .usb_product = 1 },
	{ .model = "Fake Nikon", .port = 4, .operations = 9, .usb_vendor = 0x04b0, .usb_product = 1 },
	{ .model = "Fake X", .port = 4, .operations = 9, .usb_vendor = 0x04cb, .usb_product = 1 },
	{ .model = "Fake old", .port = 4, .operations = 0, .usb_vendor = 0x04b0, .usb_product = 2 },
	{ .model = "Fake A7 (MTP mode)", .port = 4, .usb_vendor = 0x054c, .usb_product = 1 },
};

EXPORT int gp_abilities_list_new(void **list) { *list = malloc(1); return 0; }
EXPORT int gp_abilities_list_free(void *list) { free(list); return 0; }
EXPORT int gp_abilities_list_load(void *list, void *context) { return 0; }
EXPORT int gp_abilities_list_count(void *list) { return sizeof models / sizeof *models; }
EXPORT int gp_abilities_list_get_abilities(void *list, int number, Abilities *to)
{
	*to = models[number];
	return 0;
}

/* Ports. Every path is one. */

EXPORT int gp_port_info_list_new(PortList **list) { *list = calloc(1, sizeof **list); return 0; }
EXPORT int gp_port_info_list_free(PortList *list) { free(list); return 0; }
EXPORT int gp_port_info_list_load(PortList *list) { return 0; }
EXPORT int gp_port_info_list_lookup_path(PortList *list, const char *path)
{
	list->ports[list->count] = port_at(path);
	return list->count++;
}
EXPORT int gp_port_info_list_get_info(PortList *list, int number, Port **port)
{
	*port = list->ports[number];
	return 0;
}
EXPORT int gp_port_new(Port ***port) { *port = calloc(1, sizeof **port); return 0; }
EXPORT int gp_port_free(Port **port) { free(port); return 0; }
EXPORT int gp_port_set_info(Port **port, Port *info) { *port = info; return 0; }
EXPORT int gp_port_usb_find_device(Port **port, int vendor, int product) { return 0; }
EXPORT int gp_port_open(Port **port) { return 0; }
EXPORT int gp_port_close(Port **port) { return 0; }
EXPORT int gp_port_reset(Port **port)
{
	add(*port, "resets", 1);
	fake_set((*port)->path, "confused", 0);
	return 0;
}

/* Contexts and files */

EXPORT Context *gp_context_new(void) { return calloc(1, sizeof(Context)); }
EXPORT void gp_context_unref(Context *context) { free(context); }
EXPORT void gp_context_set_error_func(Context *context, OnError on_error, void *data)
{
	context->on_error = on_error;
	context->data = data;
}
EXPORT const char *gp_result_as_string(int code) { return "Unspecified error"; }

EXPORT int gp_file_new(Buffer **file) { *file = calloc(1, sizeof **file); return 0; }
EXPORT int gp_file_unref(Buffer *file) { free(file->data); free(file); return 0; }
EXPORT int gp_file_get_data_and_size(Buffer *file, const char **data, unsigned long *size)
{
	*data = file->data;
	*size = file->size;
	return 0;
}

/* A JPEG as far as its start and end go, with a text in it. */
static void fill(Buffer *file, const char *kind, int number, int size, int jpeg)
{
	char text[64];
	int length = snprintf(text, sizeof text, "%s %d;", kind, number);
	free(file->data);
	file->size = size < 128 ? 128 : size;
	file->data = malloc(file->size);
	memset(file->data, number, file->size);
	memcpy(file->data, jpeg ? "\xff\xd8\xff\xe0" : "HEIF", 4);
	memcpy(file->data + 4, text, length);
	memcpy(file->data + file->size - 2, "\xff\xd9", 2);
}

/* Cameras */

EXPORT int gp_camera_new(Camera **camera) { *camera = calloc(1, sizeof **camera); return 0; }
EXPORT int gp_camera_set_abilities(Camera *camera, Abilities abilities)
{
	camera->abilities = abilities;
	return 0;
}
EXPORT int gp_camera_set_port_info(Camera *camera, Port *port)
{
	camera->port = port;
	return 0;
}

EXPORT int gp_camera_init(Camera *camera, Context *context)
{
	Port *port = camera->port;
	add(port, "tries", 1);
	usleep(get(port, "slow open") * 1000);
	while (get(port, "hang in open"))
		usleep(1000);
	if (get(port, "gone"))
		return -52;
	if (get(port, "held") || once_more(port, "claim errors"))
		return -53;
	if (get(port, "confused"))
		return fail(context, -10, "Timeout reading from or writing to the port");
	if (add(port, "open", 1) != 0)
		add(port, "opened twice", 1);
	camera->open = 1;
	camera->owner = pthread_self();
	add(port, "opened", 1);
	return 0;
}

EXPORT int gp_camera_exit(Camera *camera, Context *context)
{
	if (!camera->open)
		return 0;
	if (!pthread_equal(camera->owner, pthread_self()))
		add(camera->port, "wrong thread", 1);
	usleep(get(camera->port, "slow close") * 1000);
	camera->open = 0;
	add(camera->port, "open", -1);
	return 0;
}
EXPORT int gp_camera_unref(Camera *camera) { gp_camera_exit(camera, NULL); free(camera); return 0; }

static int files_in_memory(Port *port)
{
	File *file;
	int count = 0;
	for (file = port->files; file; file = file->next)
		count += !strstr(file->path.folder, "DCIM");
	return count;
}

static File *new_file(Port *port, int photo, int raw, double delay)
{
	File *file = calloc(1, sizeof *file), **end = &port->files;
	int number = add(port, "files", 1);
	file->photo = photo;
	file->raw = raw;
	file->due = now() + delay;
	if (get(port, "to card") || get(port, "target")) {
		strcpy(file->path.folder, "/store_00010001/DCIM/100FAKE");
		sprintf(file->path.name, "IMG_%04d.%s", photo, raw ? "CR3" : "JPG");
	} else if (get(port, "to buffer")) {
		strcpy(file->path.folder, "/store_10000001");
		sprintf(file->path.name, "DSCF%04d.%s", photo, raw ? "RAF" : "JPG");
	} else {
		strcpy(file->path.folder, "/");
		sprintf(file->path.name, "capt%04d.%s", number, raw ? "cr3" : "jpg");
	}
	while (*end)
		end = &(*end)->next;
	return *end = file;
}

EXPORT int gp_camera_capture_preview(Camera *camera, Buffer *file, Context *context)
{
	Port *port = camera->port;
	int code = enter(camera, context, "hang in preview");
	if (code)
		return code;
	usleep(get(port, "preview ms") * 1000);
	if (get(port, "no preview"))
		return fail(context, -6, "Sorry, your camera does not support LiveView mode");
	/* As a Fujifilm camera does. */
	if (camera->abilities.usb_vendor == 0x04cb && files_in_memory(port))
		return fail(context, -1, "PTP Device Busy");
	/* So many connections are no good, each for as long as it lasts. */
	if (get(port, "opened") <= get(port, "bad connections"))
		return fail(context, -7, "PTP I/O Error");
	if (get(port, "preview errors") && once_more(port, "preview errors")) {
		if (get(port, "battery empty"))
			return fail(context, -1, "Liveview cannot start: Battery exhausted");
		return fail(context, -7, "PTP I/O Error");
	}
	if (once_more(port, "empty previews")) {
		file->size = 0;
		return 0;
	}
	/* Somebody presses the shutter button of the camera. */
	if (once_more(port, "button"))
		new_file(port, 1000, 0, 0);
	fill(file, "live", add(port, "previews", 1) + 1, get(port, "preview size"), 1);
	return 0;
}

EXPORT int gp_camera_capture(Camera *camera, int type, Path *path, Context *context)
{
	Port *port = camera->port;
	int photo, code = enter(camera, context, "hang in capture");
	double late = get(port, "second file ms") / 1000.0;
	File *file;
	if (code)
		return code;
	if (once_more(port, "busy"))
		return fail(context, -110, "PTP Device Busy");
	if (get(port, "no focus"))
		return fail(context, -1, "Canon EOS Capture failed to release: Perhaps no focus?");
	if (files_in_memory(port) >= 3)
		return fail(context, -110, "The camera's memory is full");
	usleep(get(port, "capture ms") * 1000);
	photo = add(port, "photos", 1) + 1;
	if (get(port, "unplug in capture")) {
		fake_set(port->path, "gone", -7);
		return -7;
	}
	switch (get(port, "kind")) {
	case 1: /* only raw */
		file = new_file(port, photo, 1, 0);
		break;
	case 2: /* raw, then the JPEG */
		file = new_file(port, photo, 1, 0);
		new_file(port, photo, 0, late);
		break;
	case 3: /* the JPEG, then raw */
		file = new_file(port, photo, 0, 0);
		new_file(port, photo, 1, late);
		break;
	default:
		file = new_file(port, photo, 0, 0);
	}
	if (get(port, "fails but takes"))
		return fail(context, -1, NULL);
	file->told = 1;
	*path = file->path;
	return 0;
}

EXPORT int gp_camera_wait_for_event(Camera *camera, int wait, int *type, void **data, Context *context)
{
	Port *port = camera->port;
	double until = now() + wait / 1000.0;
	File *file;
	int code = enter(camera, context, "hang in event");
	*type = 1;
	*data = NULL;
	if (code)
		return code;
	do {
		for (file = port->files; file; file = file->next) {
			if (file->told || file->due > now())
				continue;
			file->told = 1;
			*type = 2;
			*data = malloc(sizeof(Path));
			memcpy(*data, &file->path, sizeof(Path));
			return 0;
		}
		if (get(port, "talks") || once_more(port, "settings changed")) {
			*type = 0;
			*data = strdup("PTP Property d001 changed");
			return 0;
		}
		if (get(port, "never waits"))
			return 0;
		usleep(wait ? 500 : 0);
	} while (now() < until);
	return 0;
}

static File **file_at(Port *port, const char *folder, const char *name)
{
	File **file = &port->files;
	while (*file && (strcmp((*file)->path.folder, folder) || strcmp((*file)->path.name, name)))
		file = &(*file)->next;
	return file;
}

EXPORT int gp_camera_file_get(Camera *camera, const char *folder, const char *name, int type,
			      Buffer *to, Context *context)
{
	Port *port = camera->port;
	int code = enter(camera, context, "hang in download");
	File *file = *file_at(port, folder, name);
	if (code)
		return code;
	if (!file || type != 1)
		return -108;
	if (once_more(port, "download errors"))
		return fail(context, -7, "PTP I/O Error");
	if (file->raw)
		add(port, "raw downloads", 1);
	fill(to, "photo", file->photo, get(port, "photo size"), !file->raw && !get(port, "heif"));
	return 0;
}

EXPORT int gp_camera_file_delete(Camera *camera, const char *folder, const char *name, Context *context)
{
	Port *port = camera->port;
	int code = enter(camera, context, "hang in delete");
	File **file = file_at(port, folder, name), *gone = *file;
	if (code)
		return code;
	if (!gone)
		return -108;
	add(port, strstr(folder, "DCIM") ? "deleted from card" : "deleted", 1);
	*file = gone->next;
	free(gone);
	return 0;
}

EXPORT int gp_camera_get_storageinfo(Camera *camera, Storage **storages, int *count, Context *context)
{
	Storage *s = calloc(2, sizeof *s);
	*storages = s;
	*count = 2;
	s[0].fields = s[1].fields = 1 | 16;
	strcpy(s[0].folder, "/store_00010001");
	s[0].type = 4;
	strcpy(s[1].folder, "/store_10000001");
	s[1].type = get(camera->port, "buffer is a card") ? 4 : 3;
	return enter(camera, context, "hang in setting");
}

/* The setting for where photos go: 0 is the camera's memory, 1 the card. */

static const char *targets[] = { "Internal RAM", "Memory card" };

EXPORT int gp_camera_get_single_config(Camera *camera, const char *name, Widget **widget, Context *context)
{
	int code = enter(camera, context, "hang in setting");
	if (code)
		return code;
	if (strcmp(name, "capturetarget") || get(camera->port, "no target"))
		return fail(context, -1, NULL);
	*widget = calloc(1, sizeof **widget);
	(*widget)->port = camera->port;
	(*widget)->target = get(camera->port, "target");
	return 0;
}
EXPORT int gp_camera_set_single_config(Camera *camera, const char *name, Widget *widget, Context *context)
{
	int code = enter(camera, context, "hang in setting");
	if (code)
		return code;
	add(camera->port, "settings", 1);
	fake_set(camera->port->path, "target", widget->target);
	return 0;
}
EXPORT int gp_widget_unref(Widget *widget) { free(widget); return 0; }
EXPORT int gp_widget_get_type(Widget *widget, int *type) { *type = 5; return 0; }
EXPORT int gp_widget_get_value(Widget *widget, const char **value)
{
	*value = targets[widget->target];
	return 0;
}
EXPORT int gp_widget_set_value(Widget *widget, const char *value)
{
	widget->target = strcmp(value, targets[0]) != 0;
	return 0;
}
EXPORT int gp_widget_count_choices(Widget *widget) { return 2; }
EXPORT int gp_widget_get_choice(Widget *widget, int number, const char **choice)
{
	*choice = targets[number];
	return 0;
}
