// Test-only Win32 HID transport for the scratch SDL build in virtual_input.py.
// SDL's device filtering, joystick discovery, Triton driver and gamepad API
// all stay in place. No real HID handles, XInput calls or driver installs.
#include "../hidapi/hidapi.h"
#include <windows.h>

struct hid_device_ {
    unsigned int report;
    HANDLE device_handle;
    BOOL read_pending, use_hid_write_output_report, metadata_only;
    OVERLAPPED ol;
    unsigned int output_report_length;
    struct hid_device_info *device_info;
};

// Real kernel sharing checks on four scratch files. Never pass any system
// HID path to CreateFile. Only the simulated driver uses this transport.
static char paths[4][1024];
static struct hid_device_info devices[4];
static struct hid_device_info *ack;
static wchar_t *hid_internal_UTF8toUTF16(const char *path)
{
    int n = MultiByteToWideChar(CP_UTF8, MB_ERR_INVALID_CHARS, path, -1, NULL, 0);
    if (!n) return NULL;
    wchar_t *wide = SDL_calloc(n, sizeof(*wide));
    if (wide) MultiByteToWideChar(CP_UTF8, MB_ERR_INVALID_CHARS, path, -1, wide, n);
    return wide;
}
static HANDLE open_device(const wchar_t *path, BOOL rw)
{
    return CreateFileW(path, rw ? GENERIC_READ | GENERIC_WRITE : 0,
                       FILE_SHARE_READ | FILE_SHARE_WRITE, NULL, OPEN_EXISTING,
                       FILE_FLAG_OVERLAPPED, NULL);
}
static void HidD_SetNumInputBuffers(HANDLE device, int n) {}
static hid_device *new_hid_device(void)
{
    hid_device *dev = SDL_calloc(1, sizeof(*dev));
    dev->device_handle = INVALID_HANDLE_VALUE;
    dev->output_report_length = 64;
    return dev;
}
static void free_hid_device(hid_device *dev)
{
    if (dev->device_handle != INVALID_HANDLE_VALUE) CloseHandle(dev->device_handle);
    SDL_free(dev);
}
static struct hid_device_info *hid_internal_get_device_info(const wchar_t *wide, HANDLE file)
{
    for (int i = 0; i < 4; ++i) {
        wchar_t *path = hid_internal_UTF8toUTF16(paths[i]);
        const bool match = path && !SDL_wcscmp(wide, path);
        SDL_free(path);
        if (match) return &devices[i];
    }
    return NULL;
}

int hid_init(void) { return 0; }
int hid_exit(void) { return 0; }

struct hid_device_info *hid_enumerate(unsigned short vendor, unsigned short product)
{
    const char *root = SDL_getenv("PADRELAY_QA_HID");
    struct hid_device_info *head = NULL;
    for (int i = 0; i < 4; ++i) {
        const unsigned short pid = 0x1302 + i;
        const hid_bus_type bus = i == 1 ? HID_API_BUS_BLUETOOTH : HID_API_BUS_USB;
        if ((vendor && vendor != 0x28de) || (product && product != pid) ||
            HIDAPI_IGNORE_DEVICE(bus, 0x28de, pid, 0xff00, 1, false, false)) continue;
        struct hid_device_info *d = &devices[i];
        if (root) {
            SDL_snprintf(paths[i], sizeof(paths[i]), "%s\\%04x.pad", root, pid);
            d->path = paths[i];
        } else {
            d->path = (char *[]){"USB", "BLE", "Proteus", "Nereid"}[i];
        }
        d->vendor_id = 0x28de;
        d->product_id = pid;
        d->product_string = L"Steam Controller";
        d->usage_page = 0xff00;
        d->usage = 1;
        d->bus_type = bus;
        d->interface_number = 2;
        d->next = head;
        head = d;
    }
    return head;
}

void hid_free_enumeration(struct hid_device_info *devs) {}
hid_device *hid_open(unsigned short vid, unsigned short pid, const wchar_t *serial) { return NULL; }
hid_device *hid_open_path(const char *path)
{
    hid_device *dev = new_hid_device();
    if (SDL_getenv("PADRELAY_QA_HID")) {
        wchar_t *wide = hid_internal_UTF8toUTF16(path);
        dev->device_info = hid_internal_get_device_info(wide, NULL);
        if (dev->device_info) dev->device_handle = open_device(wide, TRUE);
        // Match upstream HIDAPI. A zero-access handle can still enumerate
        // attributes even when Windows denies the actual input reader.
        if (dev->device_info && dev->device_handle == INVALID_HANDLE_VALUE) {
            dev->device_handle = open_device(wide, FALSE);
            dev->metadata_only = TRUE;
        }
        SDL_free(wide);
        if (dev->device_handle == INVALID_HANDLE_VALUE) {
            free_hid_device(dev);
            return NULL;
        }
    }
    return dev;
}
void hid_close(hid_device *dev) { free_hid_device(dev); }
int hid_set_nonblocking(hid_device *dev, int value) { return 0; }
int hid_read(hid_device *dev, unsigned char *data, size_t length)
{
    if (dev->metadata_only) return -1;
    if (length >= 3 && ack && dev->device_info == ack) {
        ack = NULL;
        data[0] = 0x44;
        data[1] = 0x37;
        data[2] = 0x11;
        return 3;
    }
    // One A-down report per pump, including before the puck is opened.
    if (length < 64 || ++dev->report % 2 == 0) return 0;
    SDL_memset(data, 0, 64);
    data[0] = 0x45;
    data[1] = (Uint8)dev->report;
    const char *root = SDL_getenv("PADRELAY_QA_HID");
    if (root) {
        char pressed[1024];
        SDL_snprintf(pressed, sizeof(pressed), "%s\\pressed", root);
        wchar_t *wide = hid_internal_UTF8toUTF16(pressed);
        data[2] = GetFileAttributesW(wide) != INVALID_FILE_ATTRIBUTES;
        SDL_free(wide);
    } else {
        data[2] = 1;
    }
    return 64;
}
int hid_read_timeout(hid_device *dev, unsigned char *data, size_t length, int timeout)
{ return hid_read(dev, data, length); }
int hid_send_feature_report(hid_device *dev, const unsigned char *data, size_t n) { return (int)n; }
int hid_write(hid_device *dev, const unsigned char *data, size_t n)
{
    if (dev->metadata_only) return -1;
    if (n == 4 && data[0] == 0x86) ack = dev->device_info;
    return (int)n;
}
int hid_get_feature_report(hid_device *dev, unsigned char *data, size_t n) { return -1; }
int hid_get_input_report(hid_device *dev, unsigned char *data, size_t n) { return -1; }
int hid_get_report_descriptor(hid_device *dev, unsigned char *data, size_t n) { return -1; }
struct hid_device_info *hid_get_device_info(hid_device *dev) { return dev->device_info; }
int hid_get_manufacturer_string(hid_device *dev, wchar_t *s, size_t n) { return -1; }
int hid_get_product_string(hid_device *dev, wchar_t *s, size_t n) { return -1; }
int hid_get_serial_number_string(hid_device *dev, wchar_t *s, size_t n) { return -1; }
int hid_get_indexed_string(hid_device *dev, int index, wchar_t *s, size_t n) { return -1; }
const wchar_t *hid_error(hid_device *dev) { return L"Simulated controller"; }
