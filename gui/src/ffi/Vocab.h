#pragma once

#include "ffi/Result.h"

namespace esotereel {
class ClientState;

class Vocab {
  public:
    // GUI が出せるタグと渡せる arg（ActionVocab.h の定数）を
    // gui-lib の語彙レジストリへ申告します。
    static Result<void> registerVocab(ClientState *state);
};

} // namespace esotereel
