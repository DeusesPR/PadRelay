// Test-only Win32 HID transport for the scratch SDL build in virtual_input.py.
// SDL's device filtering, joystick discovery, Triton driver and gamepad API
// all stay in place. No real HID handles, XInput calls or driver installs.
#include "../hidapi/hidapi.h"

struct hid_device_ {
    unsigned int report;
};

int hid_init(void) { return 0; }
int hid_exit(void) { return 0; }

struct hid_device_info *hid_enumerate(unsigned short vendor, unsigned short product)
{
    static struct hid_device_info devices[4];
    struct hid_device_info *head = NULL;
    for (int i = 0; i < 4; ++i) {
        const unsigned short pid = 0x1302 + i;
        const hid_bus_type bus = i == 1 ? HID_API_BUS_BLUETOOTH : HID_API_BUS_USB;
        if ((vendor && vendor != 0x28de) || (product && product != pid) ||
            HIDAPI_IGNORE_DEVICE(bus, 0x28de, pid, 0xff00, 1, false, false)) continue;
        struct hid_device_info *d = &devices[i];
        d->path = (char *[]){"USB", "BLE", "Proteus", "Nereid"}[i];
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
hid_device *hid_open_path(const char *path) { return SDL_calloc(1, sizeof(hid_device)); }
void hid_close(hid_device *dev) { SDL_free(dev); }
int hid_set_nonblocking(hid_device *dev, int value) { return 0; }
int hid_read(hid_device *dev, unsigned char *data, size_t length)
{
    // One A-down report per pump, including before the puck is opened.
    if (length < 64 || ++dev->report % 2 == 0) return 0;
    SDL_memset(data, 0, 64);
    data[0] = 0x45;
    data[1] = (Uint8)dev->report;
    data[2] = 1;
    return 64;
}
int hid_read_timeout(hid_device *dev, unsigned char *data, size_t length, int timeout)
{ return hid_read(dev, data, length); }
int hid_send_feature_report(hid_device *dev, const unsigned char *data, size_t n) { return (int)n; }
int hid_write(hid_device *dev, const unsigned char *data, size_t n) { return (int)n; }
int hid_get_feature_report(hid_device *dev, unsigned char *data, size_t n) { return -1; }
int hid_get_input_report(hid_device *dev, unsigned char *data, size_t n) { return -1; }
int hid_get_report_descriptor(hid_device *dev, unsigned char *data, size_t n) { return -1; }
struct hid_device_info *hid_get_device_info(hid_device *dev) { return NULL; }
int hid_get_manufacturer_string(hid_device *dev, wchar_t *s, size_t n) { return -1; }
int hid_get_product_string(hid_device *dev, wchar_t *s, size_t n) { return -1; }
int hid_get_serial_number_string(hid_device *dev, wchar_t *s, size_t n) { return -1; }
int hid_get_indexed_string(hid_device *dev, int index, wchar_t *s, size_t n) { return -1; }
const wchar_t *hid_error(hid_device *dev) { return L"Simulated controller"; }
