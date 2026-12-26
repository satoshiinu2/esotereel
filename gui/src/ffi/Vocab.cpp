#include "Vocab.h"
#include "ActionVocab.h"
#include "ClientState.h"
#include "StringView.h"

#include "esotereel_gui_helper.h"
#include "ffi/ClientState.h"

namespace esotereel {

Result<void> Vocab::registerVocab(ClientState *state) {
    if (!state) {
        return Result<void>::err("State is null");
    }
    const QStringList tags = vocab::allTags();
    const QVector<vocab::ArgDefinition> args = vocab::argDefinitions();
    const QByteArray source = QByteArray(vocab::kSourceGui);

    QVector<QByteArray> packedTags;
    packedTags.reserve(tags.size());
    for (const QString &tag : tags) {
        packedTags.append(tag.toUtf8());
    }
    QVector<esotereel_gui_helper::FfiContextTagDefinitionView> tagViews;
    tagViews.reserve(tags.size());
    for (const QByteArray &tag : packedTags) {
        tagViews.append({StringView::fromQUtf8String(tag),
                         StringView::fromQUtf8String(source)});
    }

    struct PackedArg {
        QByteArray name;
        QVector<QByteArray> suppliedWhenTags;
        QVector<QByteArray> suppliedInPlacements;
        QVector<esotereel_gui_helper::FfiStringView> tagViews;
        QVector<esotereel_gui_helper::FfiStringView> placementViews;
    };
    QVector<PackedArg> packedArgs;
    packedArgs.reserve(args.size());
    for (const vocab::ArgDefinition &arg : args) {
        PackedArg packed;
        packed.name = QByteArray(arg.name);
        for (const QString &tag : arg.suppliedWhenTags) {
            packed.suppliedWhenTags.append(tag.toUtf8());
        }
        for (const QString &placement : arg.suppliedInPlacements) {
            packed.suppliedInPlacements.append(placement.toUtf8());
        }
        packedArgs.append(std::move(packed));
    }
    QVector<esotereel_gui_helper::FfiActionArgDefinitionView> argViews;
    argViews.reserve(args.size());
    for (PackedArg &packed : packedArgs) {
        for (const QByteArray &tag : packed.suppliedWhenTags) {
            packed.tagViews.append(StringView::fromQUtf8String(tag));
        }
        for (const QByteArray &placement : packed.suppliedInPlacements) {
            packed.placementViews.append(StringView::fromQUtf8String(placement));
        }
        argViews.append({StringView::fromQUtf8String(packed.name),
                         StringView::fromQUtf8String(source),
                         packed.tagViews.data(),
                         static_cast<size_t>(packed.tagViews.size()),
                         packed.placementViews.data(),
                         static_cast<size_t>(packed.placementViews.size())});
    }

    auto result = esotereel_gui_helper::vocab_register(
        *state, tagViews.data(), static_cast<size_t>(tagViews.size()),
        argViews.data(), static_cast<size_t>(argViews.size()));
    if (!result.is_ok) {
        return Result<void>::err(OwnedString::intoStdString(result.err));
    }
    return Result<void>::ok();
}

} // namespace esotereel
