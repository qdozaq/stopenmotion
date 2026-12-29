/* A driver for libgphoto2 with cameras that are only emulated, for tests with the real
 * libgphoto2 and its real camera driver.
 *
 *   usb:900,001  a Canon EOS       usb:900,002  a Nikon       usb:900,003  a Fujifilm
 *
 * They speak PTP, the language of cameras on USB, as far as libgphoto2 2.5.34 uses it for live
 * view and photos. How they behave follows from its source code, not from real cameras. */

#include <gphoto2/gphoto2-port-info-list.h>
#include <gphoto2/gphoto2-port-result.h>
#include <gphoto2/gphoto2-port.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>
#include <unistd.h>

/* From gphoto2-port-library.h, which is not installed. */
typedef struct {
	int (*init)(GPPort *), (*exit)(GPPort *), (*open)(GPPort *), (*close)(GPPort *);
	int (*read)(GPPort *, char *, int);
	int (*check_int)(GPPort *, char *, int, int);
	int (*write)(GPPort *, const char *, int);
	int (*update)(GPPort *);
	void *serial[4];
	int (*find_device)(GPPort *, int, int);
	int (*find_device_by_class)(GPPort *, int, int, int);
	int (*clear_halt)(GPPort *, int);
	int (*msg[6])(GPPort *, int, int, int, char *, int);
	void *disk[2];
	int (*reset)(GPPort *);
} Operations;

enum { EOS = 1, NIKON, FUJI };
enum { JPEG_ONLY, RAW_AND_JPEG, RAW_ONLY };

#define OK 0x2001
#define BUSY 0x2019
#define NO_SUCH_OBJECT 0x2009
#define CARD 0x00010001
#define BUFFER 0x10000001
#define LIVE 0x80000001
#define SDRAM 0xffff0001

typedef struct Object {
	uint32_t handle, storage, parent;
	int photo, raw;
	double due;
	int told;
	struct Object *next;
} Object;

typedef struct { uint8_t *data; int size, capacity; } Bytes;

/* What one of them has and does. It lives as long as this file is loaded. */
typedef struct {
	Object *objects;
	uint32_t last_handle;
	int photos, live, session;
	uint32_t target, output, mode, shots, fuji_step;
	int told_all, status_due;
	Bytes reply[4];
	int replies;
	uint16_t data_for;
	uint32_t data_param;
	/* Who has opened it. */
	GPPort *owner;
} Body;

static Body bodies[4];

/* Settings and counters, by name. */
static struct { char name[24]; int value; } values[4][40];

static int *value(int kind, const char *name)
{
	int i = 0;
	while (values[kind][i].name[0] && strcmp(values[kind][i].name, name))
		i++;
	strcpy(values[kind][i].name, name);
	return &values[kind][i].value;
}

int emulated_get(int kind, const char *name) { return *value(kind, name); }
void emulated_set(int kind, const char *name, int to) { *value(kind, name) = to; }

/* A new camera. */
void emulated_clear(int kind)
{
	Body *b = &bodies[kind];
	while (b->objects) {
		Object *o = b->objects;
		b->objects = o->next;
		free(o);
	}
	memset(b, 0, sizeof *b);
	memset(values[kind], 0, sizeof values[kind]);
	b->last_handle = 0x100;
	b->target = 2;
	b->shots = 0;
}

static double now(void)
{
	struct timespec t;
	clock_gettime(CLOCK_MONOTONIC, &t);
	return t.tv_sec + t.tv_nsec / 1e9;
}

/* Little-endian numbers and PTP texts */

static void put(Bytes *b, const void *data, int size)
{
	if (b->size + size > b->capacity) {
		b->capacity = (b->size + size) * 2;
		b->data = realloc(b->data, b->capacity);
	}
	memcpy(b->data + b->size, data, size);
	b->size += size;
}
static void put16(Bytes *b, uint16_t x) { put(b, &x, 2); }
static void put32(Bytes *b, uint32_t x) { put(b, &x, 4); }
static void put_text(Bytes *b, const char *text)
{
	uint8_t length = strlen(text) + 1;
	put(b, &length, 1);
	do
		put16(b, *text);
	while (*text++);
}
static void put_list(Bytes *b, const uint16_t *list)
{
	int count = 0;
	while (list[count])
		count++;
	put32(b, count);
	put(b, list, count * 2);
}
static uint32_t get32(const uint8_t *data) { uint32_t x; memcpy(&x, data, 4); return x; }

/* The next thing that the computer reads. */
static Bytes *reply(Body *b, int type, int code, uint32_t number)
{
	Bytes *r = &b->reply[b->replies++];
	r->size = 0;
	put32(r, 0);
	put16(r, type);
	put16(r, code);
	put32(r, number);
	return r;
}

/* Objects */

/* SDRAM stands for the oldest one that is not on the card. */
static Object *find(Body *b, uint32_t handle)
{
	Object *o = b->objects;
	while (o && (handle == SDRAM ? o->storage == CARD : o->handle != handle))
		o = o->next;
	return o;
}

static int in_memory(Body *b)
{
	int count = 0;
	Object *o;
	for (o = b->objects; o; o = o->next)
		count += o->storage != CARD;
	return count;
}

static Object *add(Body *b, uint32_t storage, int raw, double delay)
{
	Object *o = calloc(1, sizeof *o), **end = &b->objects;
	o->handle = ++b->last_handle;
	o->storage = storage;
	o->parent = storage == CARD ? 2 : 0;
	o->raw = raw;
	o->photo = b->photos;
	o->due = now() + delay;
	while (*end)
		end = &(*end)->next;
	return *end = o;
}

static void take_away(Body *b, Object *gone)
{
	Object **o = &b->objects;
	while (*o != gone)
		o = &(*o)->next;
	*o = gone->next;
	free(gone);
}

/* What a photo or a live picture consists of. */
static void content(Bytes *to, const char *kind, int number, int raw, int size)
{
	char text[64];
	int i, start = to->size;
	put(to, raw ? "II*\0" : "\xff\xd8\xff\xe0", 4);
	put(to, text, snprintf(text, sizeof text, "%s %d;", kind, number));
	for (i = 0; to->size - start < size - 2; i++)
		put(to, &"ABCDEFGHIJKLMNOPQRSTUVWXYZ012345"[i % 32], 1);
	put(to, "\xff\xd9", 2);
}

static int size_of(int kind, Object *o)
{
	int size = *value(kind, "photo size");
	return (size ? size : 100000) * (o->raw ? 2 : 1);
}

static void expose(int kind, uint32_t storage)
{
	Body *b = &bodies[kind];
	int files = *value(kind, "files");
	double late = *value(kind, "second file ms") / 1000.0;
	b->photos++;
	++*value(kind, "photos");
	usleep(*value(kind, "exposure ms") * 1000);
	if (files != JPEG_ONLY)
		add(b, storage, 1, 0);
	if (files != RAW_ONLY)
		add(b, storage, 0, files == JPEG_ONLY ? 0 : late);
}

/* What the cameras can do */

static const uint16_t eos_operations[] = {
	0x1001, 0x1002, 0x1003, 0x1004, 0x1005, 0x1007, 0x1008, 0x1009, 0x100b, 0x101b, 0x9101,
	0x9102, 0x9110, 0x9114, 0x9115, 0x9116, 0x9117, 0x911a, 0x911d, 0x9128, 0x9129, 0x9151,
	0x9152, 0x9153, 0x9160, 0
};
static const uint16_t nikon_operations[] = {
	0x1001, 0x1002, 0x1003, 0x1004, 0x1005, 0x1007, 0x1008, 0x1009, 0x100b, 0x1015, 0x1016,
	0x90c2, 0x90c3, 0x90c7, 0x90c8, 0x9201, 0x9202, 0x9203, 0x9207, 0
};
static const uint16_t fuji_operations[] = {
	0x1001, 0x1002, 0x1003, 0x1004, 0x1005, 0x1007, 0x1008, 0x1009, 0x100b, 0x100e, 0x1015,
	0x1016, 0x1018, 0x101c, 0
};
static const uint16_t nikon_properties[] = { 0xd10b, 0xd1a2, 0xd1a4, 0 };
static const uint16_t fuji_properties[] = { 0x500d, 0xd207, 0xd209, 0xd212, 0 };
static const uint16_t nothing[] = { 0 };

static void device_info(int kind, Bytes *d)
{
	const uint16_t *operations[] = { 0, eos_operations, nikon_operations, fuji_operations };
	const uint16_t *properties[] = { 0, nothing, nikon_properties, fuji_properties };
	const char *makers[] = { 0, "Canon Inc.", "Nikon Corporation", "FUJIFILM" };
	const char *models[] = { 0, "Canon EOS R", "D750", "X-T5" };
	const uint32_t vendors[] = { 0, 0xb, 0xa, 0xe };
	put16(d, 100);
	put32(d, vendors[kind]);
	put16(d, 100);
	put_text(d, "");
	put16(d, 0);
	put_list(d, operations[kind]);
	put_list(d, nothing);
	put_list(d, properties[kind]);
	put_list(d, nothing);
	put_list(d, nothing);
	put_text(d, makers[kind]);
	put_text(d, models[kind]);
	put_text(d, "1.0");
	put_text(d, "0123");
}

static void object_info(int kind, uint32_t handle, Object *o, Bytes *d)
{
	static const char *raw_names[] = { 0, "CR3", "NEF", "RAF" };
	static const uint16_t raw_formats[] = { 0, 0xb108, 0x3000, 0xb103 };
	uint8_t rest[36] = { 0 };
	char name[32];
	int is_folder = handle == 1 || handle == 2, is_raw = o && o->raw;
	uint32_t parent = o ? o->parent : handle == 2 ? 1 : 0;
	if (handle == 1)
		strcpy(name, "DCIM");
	else if (handle == 2)
		strcpy(name, "100TESTS");
	else
		sprintf(name, "IMG_%04d.%s", o ? o->photo : 0, is_raw ? raw_names[kind] : "JPG");
	put32(d, o ? o->storage : handle == LIVE ? BUFFER : CARD);
	put16(d, is_folder ? 0x3001 : is_raw ? raw_formats[kind] : 0x3801);
	put16(d, 0);
	put32(d, o ? size_of(kind, o) : 0);
	put16(d, 0x3808);
	put(d, rest, 24);
	put32(d, parent);
	put16(d, is_folder);
	put32(d, 0);
	put32(d, 0);
	put_text(d, name);
	put_text(d, "20260102T030405");
	put_text(d, "20260102T030405");
}

/* One entry in the list of things that happened on an EOS. */
static void eos_event(Bytes *d, uint32_t type, const uint32_t *numbers, int count)
{
	int i;
	put32(d, 8 + count * 4);
	put32(d, type);
	for (i = 0; i < count; i++)
		put32(d, numbers[i]);
}

static void eos_property(Bytes *d, uint32_t property, uint32_t to)
{
	uint32_t numbers[] = { property, to };
	eos_event(d, 0xc189, numbers, 2);
}

static void eos_events(Bytes *d)
{
	Body *b = &bodies[EOS];
	Object *o;
	int waiting = 0;
	if (!b->told_all) {
		uint32_t targets[] = { 0xd11c, 3, 2, 2, 4 };
		eos_property(d, 0xd1b0, b->output);
		eos_property(d, 0xd1b1, b->mode);
		eos_property(d, 0xd11c, b->target);
		eos_event(d, 0xc18a, targets, 5);
		eos_property(d, 0xd108, 3);
	}
	if (!b->told_all || b->shots)
		eos_property(d, 0xd11b, b->shots);
	b->told_all = 1;
	b->shots = 0;
	for (o = b->objects; o; o = o->next) {
		uint32_t transfer[] = { o->handle, o->raw ? 0xb108 : 0x3801, 0, size_of(EOS, o), 0,
					0x2e474d49, 0 };
		uint32_t added[] = { o->handle, o->storage, o->raw ? 0xb108 : 0x3801, 0, 0,
				     size_of(EOS, o), o->parent, 0, 0x2e474d49, 0 };
		if (o->told)
			continue;
		if (o->due > now()) {
			waiting = 1;
			continue;
		}
		o->told = 1;
		if (o->storage == CARD)
			eos_event(d, 0xc181, added, 10);
		else
			eos_event(d, 0xc186, transfer, 7);
	}
	if (b->status_due && !waiting) {
		uint32_t done = 0;
		eos_event(d, 0xc18b, &done, 1);
		b->status_due = 0;
	}
	put32(d, 8);
	put32(d, 0);
}

static void nikon_events(Bytes *d)
{
	Body *b = &bodies[NIKON];
	Object *o;
	int waiting = 0, at = d->size;
	put16(d, 0);
	for (o = b->objects; o; o = o->next) {
		if (o->told)
			continue;
		/* One at a time: the driver of libgphoto2 loses all but one that come together. */
		if (o->due > now() || waiting) {
			waiting = 1;
			continue;
		}
		o->told = waiting = 1;
		put16(d, o->storage == CARD ? 0x4002 : 0xc101);
		put32(d, o->storage == CARD ? o->handle : SDRAM);
		++*(uint16_t *)(d->data + at);
	}
	if (b->status_due && !waiting) {
		put16(d, 0x400d);
		put32(d, 0);
		++*(uint16_t *)(d->data + at);
		b->status_due = 0;
	}
}

/* Answers one request. `d` is for its data, if it has any; returns the result. */
static int answer(int kind, uint16_t code, const uint32_t *p, Bytes *d)
{
	Body *b = &bodies[kind];
	Object *o;
	int live_size = *value(kind, "live size");
	switch (code) {
	case 0x1001:
		device_info(kind, d);
		return OK;
	case 0x1002:
		b->session = 1;
		b->told_all = 0;
		return OK;
	case 0x1003:
		b->session = 0;
		return OK;
	case 0x1004:
	case 0x9101:
		put32(d, 1);
		put32(d, kind == FUJI ? BUFFER : CARD);
		return OK;
	case 0x1005:
	case 0x9102:
		put16(d, kind == FUJI ? 3 : 4);
		put16(d, 3);
		put16(d, 0);
		put(d, (uint64_t[]){ 1 << 30, 1 << 29 }, 16);
		put32(d, 1000);
		put_text(d, "");
		put_text(d, "");
		return OK;
	case 0x1007: {
		int at = d->size;
		put32(d, 0);
		if (kind != FUJI && (p[2] == 0xffffffff || !p[2]))
			put32(d, 1), ++*(uint32_t *)(d->data + at);
		if (kind != FUJI && (p[2] == 1 || !p[2]))
			put32(d, 2), ++*(uint32_t *)(d->data + at);
		for (o = b->objects; o; o = o->next) {
			int is_top = o->storage != CARD;
			if (o->due > now() || (kind != FUJI && is_top))
				continue;
			if (p[2] && p[2] != (is_top ? 0xffffffff : o->parent))
				continue;
			put32(d, o->handle);
			++*(uint32_t *)(d->data + at);
		}
		return OK;
	}
	case 0x1008:
		o = find(b, p[0]);
		if (!o && p[0] > 2 && !(p[0] == LIVE && b->live))
			return NO_SUCH_OBJECT;
		object_info(kind, p[0], o, d);
		return OK;
	case 0x1009:
	case 0x101b: {
		Bytes all = { 0 };
		int start = code == 0x101b ? p[1] : 0, size;
		if (kind == FUJI && p[0] == LIVE) {
			content(d, "live", ++*value(kind, "live pictures"), 0, live_size);
			return OK;
		}
		o = find(b, p[0]);
		if (!o)
			return NO_SUCH_OBJECT;
		content(&all, "photo", o->photo, o->raw, size_of(kind, o));
		size = all.size - start;
		if (code == 0x101b && size > (int)p[2])
			size = p[2];
		put(d, all.data + start, size);
		free(all.data);
		/* A Nikon forgets it as soon as the computer has it. */
		if (p[0] == SDRAM) {
			++*value(kind, "deleted");
			take_away(b, o);
		}
		return OK;
	}
	case 0x100b:
		if (p[0] == LIVE)
			return OK;
		/* What was in the memory of a Nikon is gone once it was read: libgphoto2 says that a
		 * D90 answers like this. */
		o = p[0] == SDRAM ? NULL : find(b, p[0]);
		if (!o)
			return NO_SUCH_OBJECT;
		*value(kind, o->storage == CARD ? "deleted from card" : "deleted") += 1;
		take_away(b, o);
		return OK;

	/* EOS */
	case 0x9114:
	case 0x9115:
	case 0x911d:
	case 0x9151:
	case 0x9160:
		return OK;
	case 0x9116:
		eos_events(d);
		return OK;
	case 0x9117:
		o = find(b, p[0]);
		if (!o)
			return NO_SUCH_OBJECT;
		++*value(kind, "deleted");
		take_away(b, o);
		return OK;
	case 0x911a:
		b->shots = 999;
		return OK;
	case 0x9128:
		if (p[0] != 2)
			return OK;
		if (in_memory(b) > 3 || b->status_due)
			return BUSY;
		expose(EOS, b->target == 4 ? BUFFER : CARD);
		b->status_due = 1;
		return OK;
	case 0x9129:
		return OK;
	case 0x9152:
		b->output = 0;
		b->live = 0;
		return OK;
	case 0x9153:
		if (!(b->output & 2) || !b->mode)
			return BUSY;
		b->live = 1;
		/* Now and then there is none yet. */
		if (++*value(kind, "live requests") % 5 == 0)
			return 0xa102;
		put32(d, 0);
		put32(d, 1);
		content(d, "live", ++*value(kind, "live pictures"), 0, live_size);
		*(uint32_t *)(d->data + 12) = d->size - 12;
		put32(d, 12);
		put32(d, 3);
		put32(d, 0);
		return OK;

	/* Nikon */
	case 0x90c2:
		b->mode = p[0];
		return OK;
	case 0x90c3:
		return OK;
	case 0x90c7:
		nikon_events(d);
		return OK;
	case 0x90c8:
		return OK;
	case 0x9201:
		b->live = 1;
		return OK;
	case 0x9202:
		b->live = 0;
		return OK;
	case 0x9203:
		if (!b->live)
			return 0xa00b;
		if (++*value(kind, "live requests") % 5 == 0)
			return BUSY;
		content(d, "head", 0, 1, 384);
		content(d, "live", ++*value(kind, "live pictures"), 0, live_size);
		return OK;
	case 0x9207:
		if (*value(kind, "no focus"))
			return 0xa002;
		if (in_memory(b) || b->status_due)
			return BUSY;
		expose(NIKON, p[1] ? BUFFER : CARD);
		b->status_due = 1;
		return OK;

	/* Fujifilm */
	case 0x100e:
		if (b->fuji_step == 0x0304)
			expose(FUJI, BUFFER);
		return OK;
	case 0x1018:
		b->live = 0;
		return OK;
	case 0x101c:
		if (in_memory(b))
			return BUSY;
		b->live = 1;
		return OK;
	case 0x1015:
		switch (p[0]) {
		case 0xd1a4:
			put32(d, in_memory(b) ? 1 << 12 : 0);
			break;
		case 0xd1a2:
			put(d, b->live ? "\1" : "\0", 1);
			break;
		case 0xd209:
			put16(d, *value(kind, "no focus") ? 3 : 2);
			break;
		case 0xd212:
			put16(d, 0);
			break;
		default:
			put32(d, 1);
		}
		return OK;
	}
	fprintf(stderr, "emulated camera %d: unknown request %04x\n", kind, code);
	return 0x2005;
}

static int has_data(uint16_t code)
{
	static const uint16_t codes[] = { 0x1001, 0x1004, 0x1005, 0x1007, 0x1008, 0x1009, 0x101b,
					  0x1015, 0x9101, 0x9102, 0x9116, 0x9153, 0x90c7, 0x9203 };
	unsigned i;
	for (i = 0; i < sizeof codes / sizeof *codes; i++)
		if (codes[i] == code)
			return 1;
	return 0;
}

/* The port */

static int kind_of(GPPort *port)
{
	int bus = 0, kind = 0;
	sscanf(port->settings.usb.port, "usb:%d,%d", &bus, &kind);
	return kind;
}

static int check(GPPort *port)
{
	if (*value(kind_of(port), "gone"))
		return GP_ERROR_IO_USB_FIND;
	while (*value(kind_of(port), "hang"))
		usleep(1000);
	return GP_OK;
}

static int port_open(GPPort *port)
{
	int kind = kind_of(port), result = check(port);
	Body *b = &bodies[kind];
	if (result < 0)
		return result;
	if (*value(kind, "held") || b->owner)
		return GP_ERROR_IO_USB_CLAIM;
	b->owner = port;
	b->replies = 0;
	++*value(kind, "opened");
	return GP_OK;
}

static int port_close(GPPort *port)
{
	/* Also called for ports that could not be opened. */
	Body *b = &bodies[kind_of(port)];
	if (b->owner == port)
		b->owner = NULL;
	return GP_OK;
}

static int port_write(GPPort *port, const char *bytes, int size)
{
	int kind = kind_of(port), result = check(port), done, i;
	Body *b = &bodies[kind];
	const uint8_t *in = (const uint8_t *)bytes;
	uint32_t number, p[5] = { 0 };
	uint16_t type, code;
	Bytes *data;
	if (result < 0)
		return result;
	if (size < 12)
		return size;
	type = in[4] | in[5] << 8;
	code = in[6] | in[7] << 8;
	number = get32(in + 8);
	++*value(kind, "requests");
	b->replies = 0;
	if (*value(kind, "stale")) {
		/* The end of an answer to somebody else, for ever. */
		put(reply(b, 2, 0x1007, 6), p, 20);
		*(uint32_t *)b->reply[0].data = b->reply[0].size;
		return size;
	}
	if (type == 2) {
		/* The data for the request before. */
		if (code == 0x9110) {
			uint32_t property = get32(in + 16), to = get32(in + 20);
			if (property == 0xd1b0)
				b->output = to;
			if (property == 0xd1b1)
				b->mode = to & 0xffff;
			if (property == 0xd11c)
				b->target = to;
		} else if (b->data_param == 0xd208) {
			b->fuji_step = in[12] | in[13] << 8;
		}
		done = OK;
	} else {
		for (i = 0; i < 5 && 12 + i * 4 < size; i++)
			p[i] = get32(in + 12 + i * 4);
		b->data_param = p[0];
		if (code == 0x1016 || code == 0x9110)
			return size;
		if (!b->session && code != 0x1001 && code != 0x1002) {
			done = 0x2003;
		} else if (has_data(code)) {
			data = reply(b, 2, code, number);
			done = answer(kind, code, p, data);
			*(uint32_t *)data->data = data->size;
			if (done != OK)
				b->replies = 0;
		} else {
			done = answer(kind, code, p, NULL);
		}
	}
	*(uint32_t *)reply(b, 3, done, number)->data = 12;
	return size;
}

static int port_read(GPPort *port, char *bytes, int size)
{
	int result = check(port);
	Body *b = &bodies[kind_of(port)];
	Bytes *r = &b->reply[0], first;
	if (result < 0)
		return result;
	if (!b->replies)
		return GP_ERROR_TIMEOUT;
	if (size > r->size)
		size = r->size;
	memcpy(bytes, r->data, size);
	memmove(r->data, r->data + size, r->size - size);
	r->size -= size;
	if (!r->size) {
		first = *r;
		memmove(r, r + 1, 3 * sizeof *r);
		b->reply[3] = first;
		b->replies--;
	}
	return size;
}

static int port_check_int(GPPort *port, char *bytes, int size, int timeout)
{
	int result = check(port);
	usleep((timeout > 50 ? 50 : timeout) * 1000);
	return result < 0 ? result : GP_ERROR_TIMEOUT;
}

static int port_reset(GPPort *port)
{
	++*value(kind_of(port), "resets");
	*value(kind_of(port), "stale") = 0;
	return GP_OK;
}

static int port_find(GPPort *port, int vendor, int product)
{
	static const int vendors[] = { 0, 0x04a9, 0x04b0, 0x04cb };
	int kind = kind_of(port);
	if (kind < EOS || kind > FUJI || vendor != vendors[kind])
		return GP_ERROR_IO_USB_FIND;
	port->settings.usb.config = port->settings.usb.interface = 1;
	port->settings.usb.inep = 0x81;
	port->settings.usb.outep = 0x02;
	port->settings.usb.intep = 0x83;
	port->settings.usb.maxpacketsize = 512;
	return GP_OK;
}

static int port_class(GPPort *port, int class, int subclass, int protocol)
{
	return GP_ERROR_IO_USB_FIND;
}
static int port_nothing(GPPort *port) { return GP_OK; }
static int port_halt(GPPort *port, int end) { return GP_OK; }
static int port_message(GPPort *port, int request, int value, int index, char *bytes, int size)
{
	return GP_ERROR_IO;
}

GPPortType gp_port_library_type(void) { return GP_PORT_USB; }

int gp_port_library_list(GPPortInfoList *list)
{
	char path[32];
	int kind;
	for (kind = EOS; kind <= FUJI; kind++) {
		GPPortInfo info;
		sprintf(path, "usb:900,%03d", kind);
		gp_port_info_new(&info);
		gp_port_info_set_type(info, GP_PORT_USB);
		gp_port_info_set_name(info, "Emulated camera");
		gp_port_info_set_path(info, path);
		gp_port_info_list_append(list, info);
	}
	return GP_OK;
}

Operations *gp_port_library_operations(void)
{
	Operations *o = calloc(1, sizeof *o);
	int i;
	o->init = o->exit = o->update = port_nothing;
	o->open = port_open;
	o->close = port_close;
	o->read = port_read;
	o->check_int = port_check_int;
	o->write = port_write;
	o->find_device = port_find;
	o->find_device_by_class = port_class;
	o->clear_halt = port_halt;
	for (i = 0; i < 6; i++)
		o->msg[i] = port_message;
	o->reset = port_reset;
	return o;
}
