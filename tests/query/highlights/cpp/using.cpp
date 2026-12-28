using namespace net::inner;
//              ^ @namespace
//                   ^ @namespace
using enum net::Color;
//              ^ @type
template<typename T>
struct Derived : T {
  using typename T::Item, typename T::Other;
//                  ^ @type
//                                    ^ @type
};
