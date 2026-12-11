#pragma once

#include <concepts>
#include <type_traits>
#include <utility>

template <typename T>
    requires(std::is_arithmetic_v<T> && !std::same_as<std::remove_cv_t<T>, bool>)
class NonZeroOptional {
  public:
    using value_type = T;

    constexpr NonZeroOptional() noexcept = default;

    constexpr NonZeroOptional(T value) noexcept : value_(value) {}

    constexpr bool has_value() const noexcept {
        return value_ != 0;
    }

    constexpr explicit operator bool() const noexcept {
        return has_value();
    }

    constexpr T value() const noexcept {
        return value_;
    }

    constexpr T operator*() const noexcept {
        return value_;
    }

    constexpr T value_or(T fallback) const noexcept {
        return has_value() ? value_ : fallback;
    }

    constexpr void reset() noexcept {
        value_ = 0;
    }

    constexpr NonZeroOptional &operator=(T value) noexcept {
        value_ = value;
        return *this;
    }

    friend constexpr bool operator==(const NonZeroOptional &lhs, const NonZeroOptional &rhs) noexcept = default;

  private:
    T value_ = 0;
};
