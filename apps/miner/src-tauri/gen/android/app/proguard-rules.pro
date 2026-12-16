# Add project specific ProGuard rules here.
#
# The service's calls into the native library (src/native.rs) are found by name.
-keep class org.lataris.miner.NativeMiner {
  native <methods>;
}
