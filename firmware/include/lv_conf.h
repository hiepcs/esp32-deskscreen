#ifndef LV_CONF_H
#define LV_CONF_H

// Byte order must stay a set: LV_COLOR_16_SWAP=0, Arduino_ESP32RGBPanel
// useBigEndian=false, draw16bitRGBBitmap(). See docs/hardware.md.
#define LV_COLOR_DEPTH 16
#define LV_COLOR_16_SWAP 0

#define LV_MEM_CUSTOM 1
#define LV_MEM_CUSTOM_INCLUDE <esp_heap_caps.h>
#define LV_MEM_CUSTOM_ALLOC(size) \
  heap_caps_malloc((size), MALLOC_CAP_SPIRAM | MALLOC_CAP_8BIT)
#define LV_MEM_CUSTOM_FREE free
#define LV_MEM_CUSTOM_REALLOC(pointer, size) \
  heap_caps_realloc((pointer), (size), MALLOC_CAP_SPIRAM | MALLOC_CAP_8BIT)

#define LV_TICK_CUSTOM 1
#define LV_TICK_CUSTOM_INCLUDE "Arduino.h"
#define LV_TICK_CUSTOM_SYS_TIME_EXPR (millis())

// Montserrat only for LV_SYMBOL_* icons; text uses Be Vietnam Pro.
#define LV_FONT_MONTSERRAT_14 1
#define LV_FONT_MONTSERRAT_20 1
#define LV_FONT_MONTSERRAT_28 1
#define LV_FONT_MONTSERRAT_48 1

// Builds the bundled TJpgDec, which decodes album art.
#define LV_USE_SJPG 1

#define LV_USE_LOG 0

#endif
